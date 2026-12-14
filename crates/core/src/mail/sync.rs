//! Message sync (#586): the last 90 days of each synced folder, read-only.
//! Per folder: EXAMINE; a new UIDVALIDITY drops the folder's messages; `UID
//! SEARCH SINCE` gives the window; one metadata FETCH per 500 UIDs refreshes
//! flags and sizes; rows that left the window go; then the missing UIDs,
//! newest first and at most [`Limits::new_per_folder`], are fetched with
//! `BODY.PEEK[]` (or `BODY.PEEK[HEADER]` over the size cap) in chunks that
//! are committed one by one. Cancellation and the `email` switch are checked
//! under the Store lock before every commit, and no Store guard is held
//! across an await.
use super::{
    parse,
    presets::Preset,
    session::{Folder, Meta, ReadOnlySession, Role, Section},
    Connector, Error,
};
use crate::{
    extensions::{off_message, EMAIL},
    job::CancelToken,
    storage::{
        lock_store,
        mail::{NewMessage, SyncFolder},
        SharedStore, Store,
    },
};
use std::{collections::HashSet, time::Duration};

/// The window: messages whose INTERNALDATE falls in the last 90 days.
pub const WINDOW_DAYS: i64 = 90;
/// Automatic sync runs this often while `auto_sync` is on.
pub const INTERVAL: Duration = Duration::from_secs(15 * 60);
/// UIDs per metadata FETCH.
pub const METADATA_CHUNK: usize = 500;

/// The bounds of one sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// New messages fetched per folder and sync, newest first; the rest
    /// come with the next sync.
    pub new_per_folder: usize,
    /// Messages per body FETCH.
    pub chunk_messages: usize,
    /// The sum of RFC822.SIZE per body FETCH (a header-only fetch counts
    /// as 64 KiB), so a chunk's bytes stay bounded in memory.
    pub chunk_bytes: u64,
    /// A message larger than this is stored as its headers only.
    pub max_message: u32,
    /// A message larger than this is fetched on its own, so a body that does
    /// not arrive in time costs only that message (stored as headers).
    pub single_message: u32,
}

impl Limits {
    pub const DEFAULT: Self = Self {
        new_per_folder: 2_000,
        chunk_messages: 50,
        chunk_bytes: 16 * 1024 * 1024,
        max_message: 10 * 1024 * 1024,
        single_message: 1024 * 1024,
    };
}

/// What a header-only fetch counts toward [`Limits::chunk_bytes`].
const HEADER_COST: u64 = 64 * 1024;

/// Whether a sync fetches a folder: every selectable folder but Gmail's All
/// Mail (`\All`, a copy of everything), `\Junk`, `\Trash` and `\Drafts`.
/// INBOX and `\Sent` always sync.
pub fn syncs(role: Option<Role>, selectable: bool) -> bool {
    selectable
        && !matches!(
            role,
            Some(Role::All | Role::Junk | Role::Trash | Role::Drafts)
        )
}

/// Why a sync of one account ended early.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Cancelled: the extension turned off, maintenance or exit.
    Cancelled,
    /// The `email` extension was off at a commit boundary.
    Off(String),
    Mail(Error),
    Store(String),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Mail(error)
    }
}

/// What one sync of an account and its folders runs with.
pub struct Run<'a> {
    pub store: &'a SharedStore,
    pub cancel: &'a CancelToken,
    pub limits: Limits,
    /// The first day of the window.
    pub since: jiff::civil::Date,
    /// An automatic sync: new unread INBOX mail is queued for a count-only
    /// notification (#723). An explicit sync never queues anything.
    pub automatic: bool,
}

/// One account to sync.
pub struct Account<'a> {
    pub id: i64,
    pub preset: &'static Preset,
    pub address: &'a str,
    pub password: &'a str,
}

impl Run<'_> {
    /// Logs in, refreshes the folder list, syncs each synced folder and
    /// logs out; returns how many new messages were stored. A cancellation
    /// ends it at once, also in the middle of a command: nothing of an
    /// unfinished chunk is stored.
    pub async fn account(
        &self,
        connector: &Connector,
        account: &Account<'_>,
    ) -> Result<usize, Stop> {
        tokio::select! {
            result = self.account_inner(connector, account) => result,
            _ = crate::job::cancelled(self.cancel.flag(), Duration::from_millis(50)) => {
                Err(Stop::Cancelled)
            }
        }
    }

    async fn account_inner(
        &self,
        connector: &Connector,
        account: &Account<'_>,
    ) -> Result<usize, Stop> {
        let mut session = login(connector, account).await?;
        let folders: Vec<Folder> = session.folders().await?;
        self.commit(|s| s.mail_record_check(account.id, &folders))?;
        let synced = self.commit(|s| s.mail_sync_folders(account.id))?;
        let mut stored = 0;
        let mut opened = 0;
        for folder in &synced {
            if let Synced::Yes(count) = self
                .folder(&mut session, connector, account, folder)
                .await?
            {
                stored += count;
                opened += 1;
            }
        }
        // The messages are stored; a failed goodbye changes nothing.
        let _ = session.logout().await;
        // One refused folder is skipped quietly; all of them is worth saying.
        if opened == 0 && !synced.is_empty() {
            return Err(Stop::Mail(Error::NoFolder));
        }
        Ok(stored)
    }

    async fn folder(
        &self,
        session: &mut ReadOnlySession,
        connector: &Connector,
        account: &Account<'_>,
        folder: &SyncFolder,
    ) -> Result<Synced, Stop> {
        // A folder the server refuses to open (NO or BAD), or opens without
        // UIDVALIDITY (no stored UID could be trusted), is skipped for this
        // sync with its stored rows kept; a dropped connection or timeout
        // still ends the account.
        let examined = match session.examine(&folder.name).await {
            Ok(examined) => examined,
            Err(Error::Server) => return Ok(Synced::Skipped),
            Err(error) => return Err(error.into()),
        };
        let Some(validity) = examined.uid_validity else {
            return Ok(Synced::Skipped);
        };
        if folder.uid_validity != Some(validity)
            && self
                .commit_folder(folder.id, |s| s.mail_reset_folder(folder.id, validity))?
                .is_none()
        {
            return Ok(Synced::Skipped);
        }
        let window = if examined.exists == 0 {
            Vec::new()
        } else {
            session.search_since(self.since).await?
        };
        let mut metadata = Vec::with_capacity(window.len());
        for chunk in window.chunks(METADATA_CHUNK) {
            self.check()?;
            metadata.extend(session.metadata(chunk).await?);
        }
        // Read after any reset above. Only a folder whose window an earlier
        // sync stored in full announces new mail (#723): never a first sync,
        // one that was cancelled or cut short, or one under a new
        // UIDVALIDITY, whose mail is not new. An empty window counts, so a
        // quiet INBOX announces its first new mail (floor 0).
        let Some((stored, (last_uid, window_synced))) = self.commit_folder(folder.id, |s| {
            s.mail_apply_window(folder.id, &metadata)?;
            Ok((
                s.mail_stored_uids(folder.id)?,
                s.mail_folder_sync_state(folder.id)?,
            ))
        })?
        else {
            return Ok(Synced::Skipped);
        };
        let notify_after = (self.automatic && window_synced).then_some(last_uid);
        let stored: HashSet<u32> = stored.into_iter().collect();
        let mut missing: Vec<Meta> = metadata
            .into_iter()
            .filter(|meta| !stored.contains(&meta.uid))
            .collect();
        missing.sort_unstable_by_key(|meta| std::cmp::Reverse(meta.uid));
        let whole_window = missing.len() <= self.limits.new_per_folder;
        missing.truncate(self.limits.new_per_folder);
        let mut inserted = 0;
        for chunk in chunks(&missing, &self.limits) {
            self.check()?;
            let messages = match self.fetch(session, chunk).await {
                Ok(messages) => messages,
                Err(Stop::Mail(Error::Timeout)) if chunk.len() == 1 => {
                    let given_up = self
                        .give_up(
                            session,
                            connector,
                            account,
                            folder,
                            validity,
                            &chunk[0],
                            notify_after,
                        )
                        .await?;
                    match given_up {
                        Some(count) => {
                            inserted += count;
                            continue;
                        }
                        None => return Ok(Synced::Skipped),
                    }
                }
                Err(error) => return Err(error),
            };
            match self.commit_folder(folder.id, |s| {
                s.mail_insert_new_messages(folder.id, &messages, notify_after)
            })? {
                Some(count) => inserted += count,
                // Removed by a check while it synced.
                None => return Ok(Synced::Skipped),
            }
        }
        if whole_window
            && self
                .commit_folder(folder.id, |s| s.mail_mark_window_synced(folder.id))?
                .is_none()
        {
            return Ok(Synced::Skipped);
        }
        Ok(Synced::Yes(inserted))
    }

    /// A message whose body did not arrive in time is stored as headers
    /// only (`too_large`), so no later sync tries its body again: first a
    /// row from the metadata alone, committed before anything else, then,
    /// on a new session (the old one may be stuck in the middle of the
    /// body), its `BODY.PEEK[HEADER]` fills the headers in. Returns `None`
    /// when the folder is gone.
    #[allow(clippy::too_many_arguments)]
    async fn give_up(
        &self,
        session: &mut ReadOnlySession,
        connector: &Connector,
        account: &Account<'_>,
        folder: &SyncFolder,
        validity: u32,
        meta: &Meta,
        notify_after: Option<u32>,
    ) -> Result<Option<usize>, Stop> {
        let placeholder = NewMessage {
            meta: meta.clone(),
            parsed: parse::Parsed::default(),
            too_large: true,
        };
        let Some(count) = self.commit_folder(folder.id, |s| {
            s.mail_insert_new_messages(folder.id, std::slice::from_ref(&placeholder), notify_after)
        })?
        else {
            return Ok(None);
        };
        *session = login(connector, account).await?;
        let examined = session.examine(&folder.name).await?;
        if examined.uid_validity != Some(validity) {
            // Renumbered meanwhile: the next sync resets the folder.
            return Ok(Some(count));
        }
        match session
            .bodies(&[meta.uid], Section::Header, HEADER_COST)
            .await
        {
            Ok(found) => {
                if let Some((_, raw)) = found.into_iter().next() {
                    let parsed = parse::headers(&raw);
                    self.commit_folder(folder.id, |s| {
                        s.mail_set_headers(folder.id, meta.uid, &parsed)
                    })?;
                }
            }
            // Refused: the row keeps its metadata.
            Err(Error::Server) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(Some(count))
    }

    /// Fetches and parses one chunk: whole messages, and the headers of
    /// those over the size cap. Each reply may take longer the more the
    /// chunk's messages announce (`session::body_deadline`).
    async fn fetch(
        &self,
        session: &mut ReadOnlySession,
        chunk: &[Meta],
    ) -> Result<Vec<NewMessage>, Stop> {
        let too_large = |meta: &Meta| meta.size > self.limits.max_message;
        let mut messages = Vec::with_capacity(chunk.len());
        for (section, large) in [(Section::Whole, false), (Section::Header, true)] {
            let wanted: Vec<&Meta> = chunk
                .iter()
                .filter(|meta| too_large(meta) == large)
                .collect();
            if wanted.is_empty() {
                continue;
            }
            let announced: u64 = wanted
                .iter()
                .map(|meta| {
                    if large {
                        HEADER_COST
                    } else {
                        u64::from(meta.size)
                    }
                })
                .sum();
            let mut uids: Vec<u32> = wanted.iter().map(|meta| meta.uid).collect();
            uids.sort_unstable();
            for (uid, raw) in session.bodies(&uids, section, announced).await? {
                let Some(meta) = chunk.iter().find(|meta| meta.uid == uid) else {
                    continue;
                };
                // A server that sends more than it announced gets the
                // header treatment too.
                let large = large || raw.len() as u64 > u64::from(self.limits.max_message);
                let parsed = if large {
                    parse::headers(&raw)
                } else {
                    parse::message(&raw)
                };
                messages.push(NewMessage {
                    meta: meta.clone(),
                    parsed,
                    too_large: large,
                });
            }
        }
        Ok(messages)
    }

    /// [`Self::commit`] for one folder: `None`, writing nothing, when the
    /// folder is gone (a check removed it while the sync ran).
    fn commit_folder<T>(
        &self,
        folder: i64,
        write: impl FnOnce(&Store) -> Result<T, String>,
    ) -> Result<Option<T>, Stop> {
        self.commit(|s| {
            if s.mail_folder_exists(folder)? {
                write(s).map(Some)
            } else {
                Ok(None)
            }
        })
    }

    fn check(&self) -> Result<(), Stop> {
        if self.cancel.is_cancelled() {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Runs `write` under the Store lock, after checking there that the sync
    /// was not cancelled and `email` is on. A disable records the switch and
    /// cancels under the same lock, so nothing commits after it.
    fn commit<T>(&self, write: impl FnOnce(&Store) -> Result<T, String>) -> Result<T, Stop> {
        self.check()?;
        let store = lock_store(self.store).map_err(Stop::Store)?;
        if !store.enabled(EMAIL).map_err(Stop::Store)? {
            return Err(Stop::Off(off_message(EMAIL)));
        }
        self.check()?;
        write(&store).map_err(Stop::Store)
    }
}

/// How one folder's sync ended.
enum Synced {
    /// Opened and synced; this many new messages stored.
    Yes(usize),
    /// Refused, without UIDVALIDITY, or removed meanwhile: left as stored.
    Skipped,
}

async fn login(connector: &Connector, account: &Account<'_>) -> Result<ReadOnlySession, Stop> {
    let stream = connector.connect(account.preset).await?;
    Ok(ReadOnlySession::login(stream, account.address, account.password).await?)
}

/// The first day of the window that ends `today`.
pub fn window_start(today: jiff::civil::Date) -> jiff::civil::Date {
    today
        .checked_sub(jiff::Span::new().days(WINDOW_DAYS))
        .unwrap_or(today)
}

/// `missing` (newest first) cut into body FETCH chunks by count and bytes.
fn chunks<'a>(missing: &'a [Meta], limits: &Limits) -> Vec<&'a [Meta]> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut bytes = 0u64;
    for (index, meta) in missing.iter().enumerate() {
        let cost = if meta.size > limits.max_message {
            HEADER_COST
        } else {
            u64::from(meta.size)
        };
        let count = index - start;
        let alone = meta.size > limits.single_message && meta.size <= limits.max_message;
        let after_alone = count == 1 && {
            let previous = &missing[start];
            previous.size > limits.single_message && previous.size <= limits.max_message
        };
        if count > 0
            && (alone
                || after_alone
                || count == limits.chunk_messages
                || bytes + cost > limits.chunk_bytes)
        {
            chunks.push(&missing[start..index]);
            start = index;
            bytes = 0;
        }
        bytes += cost;
    }
    if start < missing.len() {
        chunks.push(&missing[start..]);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(uid: u32, size: u32) -> Meta {
        Meta {
            uid,
            flags: Vec::new(),
            internal_date: None,
            size,
        }
    }

    #[test]
    fn only_the_folders_worth_reading_sync() {
        assert!(syncs(None, true));
        assert!(syncs(Some(Role::Inbox), true));
        assert!(syncs(Some(Role::Sent), true));
        assert!(syncs(Some(Role::Archive), true));
        assert!(syncs(Some(Role::Flagged), true));
        for skipped in [Role::All, Role::Junk, Role::Trash, Role::Drafts] {
            assert!(!syncs(Some(skipped), true), "{skipped:?}");
        }
        assert!(!syncs(Some(Role::Inbox), false));
    }

    #[test]
    fn chunks_respect_count_and_bytes() {
        let limits = Limits {
            new_per_folder: 100,
            chunk_messages: 3,
            chunk_bytes: 1_000,
            max_message: 600,
            single_message: 600,
        };
        let missing = [
            meta(9, 100),
            meta(8, 100),
            meta(7, 100),
            meta(6, 100),
            meta(5, 900),
            meta(4, 500),
            meta(3, 400),
        ];
        let sizes: Vec<Vec<u32>> = chunks(&missing, &limits)
            .iter()
            .map(|chunk| chunk.iter().map(|meta| meta.uid).collect())
            .collect();
        // 9-7 hit the count; 6 then 5 (headers only, 64 KiB) exceeds the
        // bytes alone and goes on its own; 4 and 3 fit together.
        assert_eq!(sizes, [vec![9, 8, 7], vec![6], vec![5], vec![4, 3]]);
        // A message over the single-message size goes on its own.
        let limits = Limits {
            single_message: 300,
            ..limits
        };
        let missing = [meta(9, 100), meta(8, 400), meta(7, 100), meta(6, 100)];
        let sizes: Vec<Vec<u32>> = chunks(&missing, &limits)
            .iter()
            .map(|chunk| chunk.iter().map(|meta| meta.uid).collect())
            .collect();
        assert_eq!(sizes, [vec![9], vec![8], vec![7, 6]]);
    }

    #[test]
    fn the_window_is_ninety_days() {
        let today = jiff::civil::date(2026, 12, 14);
        assert_eq!(window_start(today), jiff::civil::date(2026, 9, 15));
    }
}
