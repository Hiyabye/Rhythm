//! A read-only IMAP session. The async-imap session stays private, so this
//! type is the whole surface: LOGIN, LIST, EXAMINE, `UID SEARCH`, `UID FETCH`
//! of metadata or `BODY.PEEK` sections, and LOGOUT. Nothing here can SELECT,
//! STORE, COPY, MOVE, EXPUNGE, APPEND, CREATE, DELETE, RENAME or
//! (UN)SUBSCRIBE, or fetch a section without `.PEEK` (which sets `\Seen`),
//! so no call can change the mailbox on the server. Every command string is
//! fixed here; callers pass only UIDs and a date.
use super::{BoxStream, Error, COMMAND_TIMEOUT};
use async_imap::{
    error::Error as ImapError,
    imap_proto::{
        AttributeValue, MailboxDatum, MailboxListData, MessageSection, NameAttribute, Response,
        SectionPath, Status,
    },
};
use serde::Serialize;
use std::future::Future;
use tokio::time::timeout;

/// The most folders one LIST may return before Rhythm stops reading it.
pub const MAX_FOLDERS: usize = 1_000;
/// The longest folder name or hierarchy delimiter, in bytes, that Rhythm
/// stores (migration 047 checks the same bound). Real names are far shorter;
/// a longer entry is skipped.
pub const MAX_NAME_BYTES: usize = 1_024;

/// A folder's role: `inbox` for the name RFC 3501 reserves, otherwise only
/// what the server marks with an RFC 6154 SPECIAL-USE attribute. Names are
/// never read for a role (Gmail's are localized).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Inbox,
    All,
    Archive,
    Drafts,
    Flagged,
    Junk,
    Sent,
    Trash,
}

/// One LIST entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// The name as the server sent it (modified UTF-7), which EXAMINE takes.
    pub name: String,
    pub delimiter: Option<String>,
    pub role: Option<Role>,
    /// False for `\Noselect` and `\NonExistent` entries.
    pub selectable: bool,
}

/// What EXAMINE reported about a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Examined {
    pub exists: u32,
    pub uid_validity: Option<u32>,
    pub uid_next: Option<u32>,
}

/// What `UID FETCH (UID FLAGS INTERNALDATE RFC822.SIZE)` reported about one
/// message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub uid: u32,
    /// Each flag as the server wrote it (`\Seen`, `$Label1`).
    pub flags: Vec<String>,
    /// INTERNALDATE as a Unix time; `None` when missing or unreadable.
    pub internal_date: Option<i64>,
    pub size: u32,
}

impl Meta {
    pub fn seen(&self) -> bool {
        self.flags
            .iter()
            .any(|flag| flag.eq_ignore_ascii_case("\\Seen"))
    }
}

/// Which `BODY.PEEK` section to fetch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// `BODY.PEEK[]`: the whole message.
    Whole,
    /// `BODY.PEEK[HEADER]`: the header block of a message over the size cap.
    Header,
}

/// The most UIDs one `UID SEARCH` reply may carry before Rhythm stops
/// reading it; a 90-day window is far smaller.
pub const MAX_SEARCH: usize = 200_000;

pub struct ReadOnlySession {
    inner: async_imap::Session<BoxStream>,
}

/// The next reply within the command timeout. (async-imap does not export
/// the reply type, so this cannot be a method.)
macro_rules! next_response {
    ($session:expr) => {
        next_response!($session, COMMAND_TIMEOUT)
    };
    ($session:expr, $deadline:expr) => {
        timeout($deadline, $session.inner.read_response())
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(|_| Error::Disconnected)?
            .ok_or(Error::Disconnected)?
    };
}

/// The longest one reply of a body FETCH may take: the command timeout plus
/// the announced size of the fetched messages at 64 KiB/s (about 190 s for
/// a 10 MiB message), so a large message on a slow link can finish while a
/// server that stops sending is still given up on.
pub fn body_deadline(announced_bytes: u64) -> std::time::Duration {
    COMMAND_TIMEOUT + std::time::Duration::from_secs(announced_bytes / (64 * 1024))
}

impl ReadOnlySession {
    /// Reads the greeting and logs in with the full address.
    pub async fn login(stream: BoxStream, address: &str, password: &str) -> Result<Self, Error> {
        let mut client = async_imap::Client::new(stream);
        let greeting = bounded(client.read_response())
            .await?
            .map_err(|_| Error::Disconnected)?
            .ok_or(Error::Disconnected)?;
        match greeting.parsed() {
            Response::Data {
                status: Status::Ok, ..
            } => {}
            // BYE, or PREAUTH, which would skip the login this session checks.
            _ => return Err(Error::Server),
        }
        match bounded(client.login(address, password)).await? {
            Ok(inner) => Ok(Self { inner }),
            Err((error, _)) => Err(login_error(error)),
        }
    }

    /// Every folder (`LIST "" *`), with roles from SPECIAL-USE attributes.
    /// RFC 6154 servers mark special-use folders in plain LIST replies.
    pub async fn folders(&mut self) -> Result<Vec<Folder>, Error> {
        bounded(self.list()).await?
    }

    async fn list(&mut self) -> Result<Vec<Folder>, Error> {
        let tag = self
            .inner
            .run_command("LIST \"\" *")
            .await
            .map_err(command_error)?;
        let mut folders = Vec::new();
        loop {
            let response = self
                .inner
                .read_response()
                .await
                .map_err(|_| Error::Disconnected)?
                .ok_or(Error::Disconnected)?;
            match response.parsed() {
                Response::MailboxData(MailboxDatum::List(entry)) => {
                    // One unusable entry is skipped rather than failing the
                    // whole account.
                    if !storable(entry) || important(entry) {
                        continue;
                    }
                    if folders.len() == MAX_FOLDERS {
                        return Err(Error::Server);
                    }
                    folders.push(folder(entry));
                }
                Response::Done {
                    tag: done, status, ..
                } if *done == tag => {
                    return match status {
                        Status::Ok => Ok(folders),
                        _ => Err(Error::Server),
                    };
                }
                Response::Data {
                    status: Status::Bye,
                    ..
                } => return Err(Error::Disconnected),
                // Other untagged data (EXISTS, a capability update) is not ours.
                _ => {}
            }
        }
    }

    /// Opens a folder read-only. EXAMINE, unlike SELECT, changes no flag on
    /// the server, \Recent included.
    pub async fn examine(&mut self, name: &str) -> Result<Examined, Error> {
        let mailbox = bounded(self.inner.examine(name))
            .await?
            .map_err(command_error)?;
        self.drain();
        Ok(Examined {
            exists: mailbox.exists,
            uid_validity: mailbox.uid_validity,
            uid_next: mailbox.uid_next,
        })
    }

    /// The UIDs of the examined folder's messages with an INTERNALDATE on or
    /// after `day` (`UID SEARCH SINCE`, which compares dates only).
    pub async fn search_since(&mut self, day: jiff::civil::Date) -> Result<Vec<u32>, Error> {
        let command = format!("UID SEARCH SINCE {}", day.strftime("%-d-%b-%Y"));
        let tag = bounded(self.inner.run_command(&command))
            .await?
            .map_err(command_error)?;
        let mut uids = Vec::new();
        loop {
            let response = next_response!(self);
            match response.parsed() {
                Response::MailboxData(MailboxDatum::Search(found)) => {
                    if uids.len() + found.len() > MAX_SEARCH {
                        return Err(Error::Server);
                    }
                    uids.extend(found.iter().copied().filter(|&uid| uid > 0));
                }
                other => {
                    if let Some(done) = done(other, &tag)? {
                        done?;
                        break;
                    }
                }
            }
        }
        self.drain();
        uids.sort_unstable();
        uids.dedup();
        Ok(uids)
    }

    /// Flags, INTERNALDATE and size of `uids` in the examined folder. A UID
    /// the server no longer has is simply missing from the result.
    pub async fn metadata(&mut self, uids: &[u32]) -> Result<Vec<Meta>, Error> {
        let mut found = Vec::with_capacity(uids.len());
        let query = "(UID FLAGS INTERNALDATE RFC822.SIZE)";
        self.fetch(uids, query, COMMAND_TIMEOUT, |attributes| {
            let mut meta = Meta {
                uid: 0,
                flags: Vec::new(),
                internal_date: None,
                size: 0,
            };
            for attribute in attributes {
                match attribute {
                    AttributeValue::Uid(uid) => meta.uid = *uid,
                    AttributeValue::Flags(flags) => {
                        meta.flags = flags.iter().map(|flag| flag.to_string()).collect()
                    }
                    AttributeValue::InternalDate(date) => meta.internal_date = internal_date(date),
                    AttributeValue::Rfc822Size(size) => meta.size = *size,
                    _ => {}
                }
            }
            if meta.uid > 0 && uids.binary_search(&meta.uid).is_ok() {
                found.push(meta);
            }
        })
        .await?;
        Ok(found)
    }

    /// One `BODY.PEEK` section of each of `uids` (sorted), as raw bytes.
    /// Each reply may take [`body_deadline`] of `announced_bytes`, the sum
    /// of the messages' RFC822.SIZE (or a header estimate).
    pub async fn bodies(
        &mut self,
        uids: &[u32],
        section: Section,
        announced_bytes: u64,
    ) -> Result<Vec<(u32, Vec<u8>)>, Error> {
        let query = match section {
            Section::Whole => "(UID BODY.PEEK[])",
            Section::Header => "(UID BODY.PEEK[HEADER])",
        };
        let mut found = Vec::with_capacity(uids.len());
        let deadline = body_deadline(announced_bytes);
        self.fetch(uids, query, deadline, |attributes| {
            let mut uid = 0;
            let mut body = None;
            for attribute in attributes {
                match attribute {
                    AttributeValue::Uid(value) => uid = *value,
                    AttributeValue::BodySection {
                        section: None,
                        data: Some(data),
                        ..
                    } if section == Section::Whole => body = Some(data.to_vec()),
                    AttributeValue::BodySection {
                        section: Some(SectionPath::Full(MessageSection::Header)),
                        data: Some(data),
                        ..
                    } if section == Section::Header => body = Some(data.to_vec()),
                    _ => {}
                }
            }
            if let Some(body) = body {
                if uid > 0 && uids.binary_search(&uid).is_ok() {
                    found.push((uid, body));
                }
            }
        })
        .await?;
        Ok(found)
    }

    /// Runs `UID FETCH <uids> <query>` and hands each FETCH reply's
    /// attributes to `each`. Each reply must arrive within `deadline`; a
    /// FETCH the server sends on its own (a flag change of
    /// another message) is filtered by the caller's UID check.
    async fn fetch(
        &mut self,
        uids: &[u32],
        query: &str,
        deadline: std::time::Duration,
        mut each: impl FnMut(&[AttributeValue<'_>]),
    ) -> Result<(), Error> {
        if uids.is_empty() {
            return Ok(());
        }
        let command = format!("UID FETCH {} {query}", uid_set(uids));
        let tag = bounded(self.inner.run_command(&command))
            .await?
            .map_err(command_error)?;
        loop {
            let response = next_response!(self, deadline);
            match response.parsed() {
                Response::Fetch(_, attributes) => each(attributes),
                other => {
                    if let Some(done) = done(other, &tag)? {
                        done?;
                        break;
                    }
                }
            }
        }
        self.drain();
        Ok(())
    }

    /// Empties async-imap's buffer of untagged replies it set aside during
    /// EXAMINE (EXISTS, RECENT, flag updates). It drops them when full rather
    /// than block, but they need not stay in memory for a whole sync.
    fn drain(&mut self) {
        while self.inner.unsolicited_responses.try_recv().is_ok() {}
    }

    pub async fn logout(mut self) -> Result<(), Error> {
        bounded(self.inner.logout()).await?.map_err(command_error)
    }
}

/// The end of the command tagged `tag`: `Some(Ok)` for OK, `Some(Err)` for a
/// refusal, `None` for any other reply; BYE is a disconnect.
fn done(
    response: &Response<'_>,
    tag: &async_imap::imap_proto::RequestId,
) -> Result<Option<Result<(), Error>>, Error> {
    match response {
        Response::Done {
            tag: done, status, ..
        } if done == tag => Ok(Some(match status {
            Status::Ok => Ok(()),
            _ => Err(Error::Server),
        })),
        Response::Data {
            status: Status::Bye,
            ..
        } => Err(Error::Disconnected),
        _ => Ok(None),
    }
}

/// `uids` (sorted) as an IMAP sequence set with ranges: `3,5:9,12`.
pub(crate) fn uid_set(uids: &[u32]) -> String {
    let mut set = String::new();
    let mut index = 0;
    while index < uids.len() {
        let start = uids[index];
        let mut end = start;
        while index + 1 < uids.len() && uids[index + 1] == end + 1 {
            index += 1;
            end = uids[index];
        }
        if !set.is_empty() {
            set.push(',');
        }
        if start == end {
            set.push_str(&start.to_string());
        } else {
            set.push_str(&format!("{start}:{end}"));
        }
        index += 1;
    }
    set
}

/// An RFC 3501 date-time (`14-Dec-2026 09:05:00 +0900`, the day possibly
/// space-padded) as a Unix time.
fn internal_date(text: &str) -> Option<i64> {
    let text = text.trim();
    let padded;
    let text = if text.as_bytes().get(1) == Some(&b'-') {
        padded = format!("0{text}");
        padded.as_str()
    } else {
        text
    };
    jiff::fmt::strtime::parse("%d-%b-%Y %H:%M:%S %z", text)
        .and_then(|time| time.to_timestamp())
        .ok()
        .map(|time| time.as_second())
}

fn storable(entry: &MailboxListData<'_>) -> bool {
    !entry.name.is_empty()
        && entry.name.len() <= MAX_NAME_BYTES
        && entry
            .delimiter
            .as_ref()
            .is_none_or(|delimiter| delimiter.len() <= MAX_NAME_BYTES)
}

/// Whether the entry is a folder marked `\Important` (RFC 8457), such as
/// Gmail's 중요, a view of messages that are also in INBOX or All Mail. Like
/// `\All` it is never synced; it is dropped here rather than stored, so it
/// is neither listed nor shown, and the role column needs no new value.
/// INBOX is never dropped.
fn important(entry: &MailboxListData<'_>) -> bool {
    !entry.name.eq_ignore_ascii_case("INBOX")
        && entry.name_attributes.iter().any(|attribute| {
            matches!(attribute, NameAttribute::Extension(extension)
                if extension.eq_ignore_ascii_case("\\Important"))
        })
}

fn folder(entry: &MailboxListData<'_>) -> Folder {
    let mut role = None;
    let mut selectable = true;
    for attribute in &entry.name_attributes {
        match attribute {
            NameAttribute::All => role = Some(Role::All),
            NameAttribute::Archive => role = Some(Role::Archive),
            NameAttribute::Drafts => role = Some(Role::Drafts),
            NameAttribute::Flagged => role = Some(Role::Flagged),
            NameAttribute::Junk => role = Some(Role::Junk),
            NameAttribute::Sent => role = Some(Role::Sent),
            NameAttribute::Trash => role = Some(Role::Trash),
            NameAttribute::NoSelect => selectable = false,
            NameAttribute::Extension(extension)
                if extension.eq_ignore_ascii_case("\\NonExistent") =>
            {
                selectable = false
            }
            _ => {}
        }
    }
    if role.is_none() && entry.name.eq_ignore_ascii_case("INBOX") {
        role = Some(Role::Inbox);
    }
    Folder {
        name: entry.name.clone().into_owned(),
        delimiter: entry.delimiter.as_deref().map(str::to_owned),
        role,
        selectable,
    }
}

/// One command within [`COMMAND_TIMEOUT`].
async fn bounded<T>(command: impl Future<Output = T>) -> Result<T, Error> {
    timeout(COMMAND_TIMEOUT, command)
        .await
        .map_err(|_| Error::Timeout)
}

fn command_error(error: ImapError) -> Error {
    match error {
        ImapError::Io(_) | ImapError::ConnectionLost => Error::Disconnected,
        _ => Error::Server,
    }
}

/// A refused LOGIN is a wrong address or password unless the server says
/// IMAP is off for the account.
fn login_error(error: ImapError) -> Error {
    match error {
        ImapError::No(text) | ImapError::Bad(text) => {
            if imap_disabled(&text) {
                Error::ImapDisabled
            } else {
                Error::Auth
            }
        }
        other => command_error(other),
    }
}

/// Only refusal texts known to mean "IMAP is off": Gmail's "Your account is
/// not enabled for IMAP use". Naver's and Daum's wording is not recorded yet
/// (#586 PR 4), so their refusals stay the auth error, whose hint already
/// says to check the IMAP setting; a loose match such as `IMAP 사용` would
/// also catch `IMAP 사용자` ("user") in a wrong-password reply.
fn imap_disabled(text: &str) -> bool {
    text.to_ascii_lowercase().contains("not enabled for imap")
}

#[cfg(test)]
mod tests {
    use super::{imap_disabled, internal_date, uid_set};

    #[test]
    fn uid_sets_use_ranges() {
        assert_eq!(uid_set(&[3, 5, 6, 7, 8, 9, 12]), "3,5:9,12");
        assert_eq!(uid_set(&[1]), "1");
        assert_eq!(uid_set(&[1, 2]), "1:2");
    }

    #[test]
    fn internal_dates_read_with_their_offset() {
        // 2026-12-14 09:05:00 +09:00 is 00:05:00 UTC.
        assert_eq!(
            internal_date("14-Dec-2026 09:05:00 +0900"),
            Some(1_797_206_700)
        );
        assert_eq!(
            internal_date(" 4-Dec-2026 00:00:00 +0000"),
            Some(1_796_342_400)
        );
        assert_eq!(internal_date("yesterday"), None);
    }

    #[test]
    fn imap_off_is_told_apart_from_a_wrong_password() {
        assert!(imap_disabled(
            "[ALERT] Your account is not enabled for IMAP use. Please visit your Gmail settings page and enable your account for IMAP access."
        ));
        assert!(imap_disabled(
            "[ALERT] Your account is not enabled for IMAP use."
        ));
        // Unrecorded or ambiguous texts stay the auth error.
        assert!(!imap_disabled(
            "[AUTHENTICATIONFAILED] IMAP 사용자 인증에 실패했습니다"
        ));
        assert!(!imap_disabled("[UNAVAILABLE] IMAP 서비스 점검 중입니다."));
        assert!(!imap_disabled("[UNAVAILABLE] IMAP 사용 설정이 필요합니다."));
        assert!(!imap_disabled(
            "[AUTHENTICATIONFAILED] Invalid credentials (Failure)"
        ));
        assert!(!imap_disabled(
            "[ALERT] Application-specific password required: https://support.google.com/accounts/answer/185833"
        ));
    }
}
