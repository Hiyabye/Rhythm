//! A read-only IMAP session. The async-imap session stays private, so this
//! type is the whole surface: LOGIN, LIST, EXAMINE and LOGOUT. Nothing here
//! can SELECT, STORE, COPY, MOVE, EXPUNGE, APPEND, CREATE, DELETE, RENAME or
//! (UN)SUBSCRIBE, so no call can change the mailbox on the server.
use super::{BoxStream, Error, COMMAND_TIMEOUT};
use async_imap::{
    error::Error as ImapError,
    imap_proto::{MailboxDatum, MailboxListData, NameAttribute, Response, Status},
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

pub struct ReadOnlySession {
    inner: async_imap::Session<BoxStream>,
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
                    if !storable(entry) {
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
        Ok(Examined {
            exists: mailbox.exists,
            uid_validity: mailbox.uid_validity,
            uid_next: mailbox.uid_next,
        })
    }

    pub async fn logout(mut self) -> Result<(), Error> {
        bounded(self.inner.logout()).await?.map_err(command_error)
    }
}

fn storable(entry: &MailboxListData<'_>) -> bool {
    !entry.name.is_empty()
        && entry.name.len() <= MAX_NAME_BYTES
        && entry
            .delimiter
            .as_ref()
            .is_none_or(|delimiter| delimiter.len() <= MAX_NAME_BYTES)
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
    use super::imap_disabled;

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
