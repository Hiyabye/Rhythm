//! Mail accounts, their folders, synced messages and the mail settings
//! (`email` extension, #586). No password, session or server text is stored;
//! `last_error` holds Rhythm's own Korean message. Messages are only ever
//! read by the mail handle and the agent CLI: no notice query, ranking, AI or
//! notice-date code touches these tables.
use super::{
    archive::search::{fts_expression, like_pattern, search_terms},
    Store,
};
use crate::mail::{
    parse::{Attachment, Parsed},
    session::{Folder, Meta, Role},
    sync::syncs,
    utf7,
};
use rusqlite::{params, params_from_iter, OptionalExtension};
use serde::Serialize;
use std::collections::HashSet;

mod notify;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MailAccount {
    pub id: i64,
    pub preset: String,
    pub address: String,
    pub created_at: String,
    pub checked_at: Option<String>,
    pub synced_at: Option<String>,
    pub last_error: Option<String>,
    pub folders: Vec<MailFolder>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MailFolder {
    pub id: i64,
    /// The name as the server sends it (modified UTF-7).
    pub name: String,
    /// The name for display, decoded from modified UTF-7.
    pub display_name: String,
    pub delimiter: Option<String>,
    pub role: Option<Role>,
    pub selectable: bool,
    /// Whether a sync fetches this folder (`mail::sync::syncs`).
    pub synced: bool,
    pub messages: u32,
    pub unread: u32,
}

/// A folder as the sync engine needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncFolder {
    pub id: i64,
    pub name: String,
    pub role: Option<Role>,
    pub uid_validity: Option<u32>,
}

/// One message in a list: newest first, without its body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MailMessageItem {
    pub id: i64,
    pub account_id: i64,
    pub folder_id: i64,
    pub subject: String,
    pub from: String,
    pub sent_at: Option<String>,
    pub received_at: String,
    pub seen: bool,
    /// Opened in Rhythm on this device (#742): local only, never sent to
    /// the server, and sync updates leave it as it is.
    pub opened: bool,
    pub flagged: bool,
    pub too_large: bool,
    pub has_attachments: bool,
    /// The start of the plain text, on one line.
    pub snippet: String,
}

/// Where a page of a folder's messages ends: the last row's receipt time
/// and id. A page after it holds the messages ordered after those values,
/// so it still works when that row has been deleted since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailCursor {
    pub received_at: String,
    pub id: i64,
}

impl MailMessageItem {
    /// The cursor of a page that ends with this message.
    pub fn cursor(&self) -> MailCursor {
        MailCursor {
            received_at: self.received_at.clone(),
            id: self.id,
        }
    }
}

/// One stored message in full. `body_html` is sanitized HTML without
/// images, never the original.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MailMessage {
    #[serde(flatten)]
    pub item: MailMessageItem,
    pub to: String,
    pub cc: String,
    pub message_id: Option<String>,
    pub flags: Vec<String>,
    pub size: u64,
    pub body_text: String,
    pub body_html: Option<String>,
    pub attachments: Vec<Attachment>,
}

/// A message across all accounts, with where it is: the agent CLI's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailRecent {
    pub item: MailMessageItem,
    pub address: String,
    pub folder: String,
    pub role: Option<Role>,
}

/// A fetched message ready to store.
#[derive(Clone, Debug)]
pub struct NewMessage {
    pub meta: Meta,
    pub parsed: Parsed,
    /// Only the header block was fetched: the message is over the size cap.
    pub too_large: bool,
}

/// The longest snippet in a list, in characters.
const SNIPPET_CHARS: usize = 160;

crate::storage::sql_text_enum!(Role {
    Inbox => "inbox",
    All => "all",
    Archive => "archive",
    Drafts => "drafts",
    Flagged => "flagged",
    Junk => "junk",
    Sent => "sent",
    Trash => "trash",
});

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ','now')";

impl Store {
    /// Every account in the order it was added, each with its folders.
    pub fn mail_accounts(&self) -> Result<Vec<MailAccount>, String> {
        let ids: Vec<i64> = self
            .connection
            .prepare("SELECT id FROM mail_accounts ORDER BY id")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get(0))?
                    .collect::<Result<_, _>>()
            })
            .map_err(|e| e.to_string())?;
        ids.into_iter()
            .map(|id| {
                self.mail_account(id)?
                    .ok_or_else(|| "메일 계정을 읽지 못했습니다.".to_string())
            })
            .collect()
    }

    pub fn mail_account(&self, id: i64) -> Result<Option<MailAccount>, String> {
        let account = self
            .connection
            .query_row(
                "SELECT id,preset,address,created_at,checked_at,synced_at,last_error
                 FROM mail_accounts WHERE id=?1",
                [id],
                |row| {
                    Ok(MailAccount {
                        id: row.get(0)?,
                        preset: row.get(1)?,
                        address: row.get(2)?,
                        created_at: row.get(3)?,
                        checked_at: row.get(4)?,
                        synced_at: row.get(5)?,
                        last_error: row.get(6)?,
                        folders: Vec::new(),
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(mut account) = account else {
            return Ok(None);
        };
        account.folders = self.mail_folders(id)?;
        Ok(Some(account))
    }

    /// The account's folders in the order they were first listed, with
    /// their message and unread counts.
    pub fn mail_folders(&self, account_id: i64) -> Result<Vec<MailFolder>, String> {
        self.connection
            .prepare(
                "SELECT f.id,f.name,f.delimiter,f.role,f.selectable,
                   (SELECT COUNT(*) FROM mail_messages m WHERE m.folder_id=f.id),
                   (SELECT COUNT(*) FROM mail_messages m WHERE m.folder_id=f.id AND m.seen=0)
                 FROM mail_folders f WHERE f.account_id=?1 ORDER BY f.id",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([account_id], |row| {
                        let name: String = row.get(1)?;
                        let role = row.get(3)?;
                        let selectable = row.get(4)?;
                        Ok(MailFolder {
                            id: row.get(0)?,
                            display_name: utf7::decode(&name),
                            name,
                            delimiter: row.get(2)?,
                            role,
                            selectable,
                            synced: syncs(role, selectable),
                            messages: row.get(5)?,
                            unread: row.get(6)?,
                        })
                    })?
                    .collect::<Result<_, _>>()
            })
            .map_err(|e| e.to_string())
    }

    /// The account's folders that a sync fetches, with their UIDVALIDITY.
    pub fn mail_sync_folders(&self, account_id: i64) -> Result<Vec<SyncFolder>, String> {
        let folders: Vec<(SyncFolder, bool)> = self
            .connection
            .prepare(
                "SELECT id,name,role,uid_validity,selectable FROM mail_folders
                 WHERE account_id=?1 ORDER BY id",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([account_id], |row| {
                        Ok((
                            SyncFolder {
                                id: row.get(0)?,
                                name: row.get(1)?,
                                role: row.get(2)?,
                                uid_validity: row.get(3)?,
                            },
                            row.get(4)?,
                        ))
                    })?
                    .collect::<Result<_, _>>()
            })
            .map_err(|e| e.to_string())?;
        Ok(folders
            .into_iter()
            .filter(|(folder, selectable)| syncs(folder.role, *selectable))
            .map(|(folder, _)| folder)
            .collect())
    }

    /// A folder's `last_uid` (the highest UID stored since its UIDVALIDITY
    /// last changed, 0 while none is) and whether its window has been stored
    /// in full since then (`window_synced`, #723).
    pub fn mail_folder_sync_state(&self, folder_id: i64) -> Result<(u32, bool), String> {
        self.connection
            .query_row(
                "SELECT last_uid,window_synced FROM mail_folders WHERE id=?1",
                [folder_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| e.to_string())
    }

    /// Records that a sync stored the folder's whole window: mail that
    /// arrives after this is new (#723).
    pub fn mail_mark_window_synced(&self, folder_id: i64) -> Result<(), String> {
        self.connection
            .execute(
                "UPDATE mail_folders SET window_synced=1 WHERE id=?1 AND window_synced=0",
                [folder_id],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// A folder's UIDVALIDITY and `last_uid`, for tests.
    #[cfg(test)]
    pub(crate) fn mail_folder_state(&self, folder_id: i64) -> Result<(Option<u32>, u32), String> {
        self.connection
            .query_row(
                "SELECT uid_validity,last_uid FROM mail_folders WHERE id=?1",
                [folder_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| e.to_string())
    }

    /// The UIDs stored for a folder, sorted.
    pub fn mail_stored_uids(&self, folder_id: i64) -> Result<Vec<u32>, String> {
        self.connection
            .prepare("SELECT uid FROM mail_messages WHERE folder_id=?1 ORDER BY uid")
            .and_then(|mut statement| {
                statement
                    .query_map([folder_id], |row| row.get(0))?
                    .collect::<Result<_, _>>()
            })
            .map_err(|e| e.to_string())
    }

    /// Starts a folder over under a new UIDVALIDITY: every stored UID is
    /// meaningless now, so its messages go.
    fn mail_reset_folder_inner(&self, folder_id: i64, uid_validity: u32) -> Result<(), String> {
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        transaction
            .execute("DELETE FROM mail_messages WHERE folder_id=?1", [folder_id])
            .map_err(|e| e.to_string())?;
        let updated = transaction
            .execute(
                "UPDATE mail_folders SET uid_validity=?2,last_uid=0,window_synced=0 WHERE id=?1",
                params![folder_id, uid_validity],
            )
            .map_err(|e| e.to_string())?;
        if updated == 0 {
            return Err(FOLDER_GONE.into());
        }
        transaction.commit().map_err(|e| e.to_string())
    }

    /// Brings a folder's stored messages in line with the window the server
    /// reported: rows whose UID is not in `window` (expunged or older than
    /// the window) go, and the others take their current flags. Returns how
    /// many rows went.
    fn mail_apply_window_inner(&self, folder_id: i64, window: &[Meta]) -> Result<usize, String> {
        let run = || -> rusqlite::Result<usize> {
            let transaction = self.connection.unchecked_transaction()?;
            let keep: HashSet<u32> = window.iter().map(|meta| meta.uid).collect();
            let stored: Vec<(i64, u32)> = transaction
                .prepare("SELECT id,uid FROM mail_messages WHERE folder_id=?1")?
                .query_map([folder_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let mut removed = 0;
            {
                let mut delete = transaction.prepare("DELETE FROM mail_messages WHERE id=?1")?;
                for (id, uid) in &stored {
                    if !keep.contains(uid) {
                        removed += delete.execute([id])?;
                    }
                }
                let mut flags = transaction.prepare(
                    "UPDATE mail_messages SET flags=?3,seen=?4
                     WHERE folder_id=?1 AND uid=?2 AND (flags<>?3 OR seen<>?4)",
                )?;
                for meta in window {
                    flags.execute(params![folder_id, meta.uid, flags_json(meta), meta.seen()])?;
                }
            }
            transaction.commit()?;
            Ok(removed)
        };
        run().map_err(|e| e.to_string())
    }

    /// Stores fetched messages of one folder in one transaction and moves
    /// its `last_uid` up. A UID already stored is left as it is.
    pub fn mail_insert_messages(
        &self,
        folder_id: i64,
        messages: &[NewMessage],
    ) -> Result<usize, String> {
        self.mail_insert_new_messages(folder_id, messages, None)
    }

    /// [`Self::mail_insert_messages`] for the automatic sync (#723): with
    /// `notify_after`, the folder's `last_uid` before this sync, the stored
    /// messages above it that arrived unread are queued for a new-mail
    /// notification in the same transaction, when the folder is INBOX and
    /// new-mail notifications may go out now. The sync passes it only for a
    /// folder whose window was stored in full before
    /// ([`Self::mail_folder_sync_state`]), so a first sync and one after a
    /// UIDVALIDITY reset queue nothing.
    pub fn mail_insert_new_messages(
        &self,
        folder_id: i64,
        messages: &[NewMessage],
        notify_after: Option<u32>,
    ) -> Result<usize, String> {
        let notify_after = match notify_after {
            Some(floor)
                if self.mail_is_inbox(folder_id)? && self.mail_notifications_allowed()? =>
            {
                Some(floor)
            }
            _ => None,
        };
        let run = || -> rusqlite::Result<usize> {
            let transaction = self.connection.unchecked_transaction()?;
            let mut inserted = 0;
            let mut queued = Vec::new();
            {
                let mut insert = transaction.prepare(
                    "INSERT OR IGNORE INTO mail_messages(folder_id,uid,message_id,subject,
                       from_address,to_addresses,sent_at,received_at,flags,seen,size,body_text,
                       body_html,attachments,too_large,cc_addresses)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
                )?;
                for message in messages {
                    let parsed = &message.parsed;
                    let received_at = message
                        .meta
                        .internal_date
                        .and_then(|time| jiff::Timestamp::from_second(time).ok())
                        .map(|time| time.to_string())
                        .or_else(|| parsed.sent_at.clone())
                        .unwrap_or_else(|| jiff::Timestamp::now().to_string());
                    let added = insert.execute(params![
                        folder_id,
                        message.meta.uid,
                        parsed.message_id,
                        parsed.subject,
                        parsed.from,
                        parsed.to,
                        parsed.sent_at,
                        received_at,
                        flags_json(&message.meta),
                        message.meta.seen(),
                        message.meta.size,
                        parsed.body_text,
                        parsed.body_html,
                        serde_json::to_string(&parsed.attachments).unwrap_or_else(|_| "[]".into()),
                        message.too_large,
                        parsed.cc,
                    ])?;
                    inserted += added;
                    if added == 1
                        && !message.meta.seen()
                        && notify_after.is_some_and(|floor| message.meta.uid > floor)
                    {
                        queued.push(transaction.last_insert_rowid());
                    }
                }
                let mut queue = transaction.prepare(&format!(
                    "INSERT OR IGNORE INTO mail_notification_queue(message_id,queued_at)
                     VALUES(?1,{NOW})"
                ))?;
                for id in queued {
                    queue.execute([id])?;
                }
            }
            transaction.execute(
                "UPDATE mail_folders SET last_uid=MAX(last_uid,
                   COALESCE((SELECT MAX(uid) FROM mail_messages WHERE folder_id=?1),0))
                 WHERE id=?1",
                [folder_id],
            )?;
            transaction.commit()?;
            Ok(inserted)
        };
        run().map_err(|e| e.to_string())
    }

    /// Records how a sync of the account ended: on success the time and no
    /// error, on failure Rhythm's message (the last good time stays).
    pub fn mail_record_sync(&self, account_id: i64, error: Option<&str>) -> Result<(), String> {
        let updated = match error {
            None => self.connection.execute(
                &format!("UPDATE mail_accounts SET synced_at={NOW},last_error=NULL WHERE id=?1"),
                [account_id],
            ),
            Some(message) => self.connection.execute(
                "UPDATE mail_accounts SET last_error=?2 WHERE id=?1",
                params![account_id, message],
            ),
        }
        .map_err(|e| e.to_string())?;
        if updated == 0 {
            return Err(GONE.into());
        }
        Ok(())
    }

    /// A folder's messages, newest first: up to `limit` ordered after
    /// `before` (a previous page's last row), or the newest.
    pub fn mail_messages(
        &self,
        folder_id: i64,
        before: Option<&MailCursor>,
        limit: u32,
    ) -> Result<Vec<MailMessageItem>, String> {
        let mut sql = format!("SELECT {ITEM_COLUMNS} {ITEM_FROM} WHERE m.folder_id=?1");
        if before.is_some() {
            sql.push_str(" AND (m.received_at,m.id) < (?3,?4)");
        }
        sql.push_str(" ORDER BY m.received_at DESC,m.id DESC LIMIT ?2");
        let mut statement = self.connection.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = match before {
            Some(before) => statement.query_map(
                params![folder_id, limit, before.received_at, before.id],
                item,
            ),
            None => statement.query_map(params![folder_id, limit], item),
        };
        rows.and_then(|rows| rows.collect::<Result<_, _>>())
            .map_err(|e| e.to_string())
    }

    /// The newest messages across every account and synced folder, with the
    /// account address and folder of each.
    pub fn mail_recent(&self, limit: u32) -> Result<Vec<MailRecent>, String> {
        let sql = format!(
            "SELECT {ITEM_COLUMNS},a.address,f.name,f.role
             FROM mail_messages m JOIN mail_folders f ON f.id=m.folder_id
             JOIN mail_accounts a ON a.id=f.account_id
             ORDER BY m.received_at DESC,m.id DESC LIMIT ?1"
        );
        self.connection
            .prepare(&sql)
            .and_then(|mut statement| {
                statement
                    .query_map([limit], |row| {
                        Ok(MailRecent {
                            item: item(row)?,
                            address: row.get(ITEM_COUNT)?,
                            folder: utf7::decode(&row.get::<_, String>(ITEM_COUNT + 1)?),
                            role: row.get(ITEM_COUNT + 2)?,
                        })
                    })?
                    .collect::<Result<_, _>>()
            })
            .map_err(|e| e.to_string())
    }

    /// The number of stored messages, for "more" in a bounded list.
    pub fn mail_message_count(&self) -> Result<u64, String> {
        self.connection
            .query_row("SELECT COUNT(*) FROM mail_messages", [], |row| {
                row.get::<_, i64>(0)
            })
            .map(|count| count.max(0) as u64)
            .map_err(|e| e.to_string())
    }

    pub fn mail_message(&self, id: i64) -> Result<Option<MailMessage>, String> {
        let sql = format!(
            "SELECT {ITEM_COLUMNS},m.to_addresses,m.message_id,m.flags,m.size,m.body_text,
               m.body_html,m.attachments,m.cc_addresses
             FROM mail_messages m JOIN mail_folders f ON f.id=m.folder_id WHERE m.id=?1"
        );
        self.connection
            .query_row(&sql, [id], |row| {
                let flags: String = row.get(ITEM_COUNT + 2)?;
                let attachments: String = row.get(ITEM_COUNT + 6)?;
                Ok(MailMessage {
                    item: item(row)?,
                    to: row.get(ITEM_COUNT)?,
                    message_id: row.get(ITEM_COUNT + 1)?,
                    flags: serde_json::from_str(&flags).unwrap_or_default(),
                    size: row.get::<_, i64>(ITEM_COUNT + 3)?.max(0) as u64,
                    body_text: row.get(ITEM_COUNT + 4)?,
                    body_html: row.get(ITEM_COUNT + 5)?,
                    attachments: serde_json::from_str(&attachments).unwrap_or_default(),
                    cc: row.get(ITEM_COUNT + 7)?,
                })
            })
            .optional()
            .map_err(|e| e.to_string())
    }

    /// Records that the person opened this message in Rhythm: a local read
    /// state only, never sent to the server. The server's flags and `seen`
    /// stay as they are, and list rows treat it as read.
    pub fn mail_mark_opened(&self, id: i64) -> Result<(), String> {
        let updated = self
            .connection
            .execute("UPDATE mail_messages SET opened=1 WHERE id=?1", [id])
            .map_err(|e| e.to_string())?;
        if updated == 0 {
            return Err(MESSAGE_GONE.into());
        }
        Ok(())
    }

    /// Messages whose subject, sender or text contains every term, newest
    /// first: terms of three or more characters through the trigram index,
    /// and every term as a literal substring (so one- and two-character
    /// Korean terms work too), as the archive search does.
    pub fn mail_search(&self, query: &str, limit: u32) -> Result<Vec<MailMessageItem>, String> {
        let terms = search_terms(query)?;
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut filters = Vec::new();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(expression) = fts_expression(&terms) {
            filters.push(
                "m.id IN (SELECT rowid FROM mail_messages_fts WHERE mail_messages_fts MATCH ?)"
                    .to_owned(),
            );
            values.push(expression.into());
        }
        for term in &terms {
            filters.push(
                "(m.subject LIKE ? ESCAPE '\\' OR m.from_address LIKE ? ESCAPE '\\'
                  OR m.body_text LIKE ? ESCAPE '\\')"
                    .to_owned(),
            );
            let pattern = like_pattern(term);
            values.extend(std::iter::repeat_n(pattern.into(), 3));
        }
        values.push(i64::from(limit).into());
        let sql = format!(
            "SELECT {ITEM_COLUMNS} {ITEM_FROM} WHERE {} ORDER BY m.received_at DESC,m.id DESC LIMIT ?",
            filters.join(" AND ")
        );
        self.connection
            .prepare(&sql)
            .and_then(|mut statement| {
                statement
                    .query_map(params_from_iter(values), item)?
                    .collect::<Result<_, _>>()
            })
            .map_err(|e| e.to_string())
    }

    /// Whether an account for this preset and address exists.
    pub fn mail_account_exists(&self, preset: &str, address: &str) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM mail_accounts WHERE preset=?1 AND address=?2)",
                params![preset, address],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// Adds an account that has just logged in, with the folders it listed,
    /// in one transaction.
    pub fn mail_add_account(
        &self,
        preset: &str,
        address: &str,
        folders: &[Folder],
    ) -> Result<MailAccount, String> {
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let inserted = transaction.execute(
            &format!(
                "INSERT INTO mail_accounts(preset,address,created_at,checked_at)
                 VALUES(?1,?2,{NOW},{NOW})"
            ),
            params![preset, address],
        );
        match inserted {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                return Err("이미 추가한 메일 계정입니다.".into());
            }
            Err(error) => return Err(error.to_string()),
        }
        let id = transaction.last_insert_rowid();
        replace_folders(&transaction, id, folders)?;
        transaction.commit().map_err(|e| e.to_string())?;
        self.mail_account(id)?
            .ok_or_else(|| "메일 계정을 저장하지 못했습니다.".into())
    }

    /// Deletes the account with its folders and messages; false when it was
    /// already gone.
    fn mail_remove_account_inner(&self, id: i64) -> Result<bool, String> {
        self.connection
            .execute("DELETE FROM mail_accounts WHERE id=?1", [id])
            .map(|deleted| deleted == 1)
            .map_err(|e| e.to_string())
    }

    /// Records a check that logged in and listed `folders`: folders keep
    /// their sync state by name, gone ones are removed with their messages,
    /// and the last error clears.
    fn mail_record_check_inner(&self, id: i64, folders: &[Folder]) -> Result<(), String> {
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let updated = transaction
            .execute(
                &format!("UPDATE mail_accounts SET checked_at={NOW},last_error=NULL WHERE id=?1"),
                [id],
            )
            .map_err(|e| e.to_string())?;
        if updated == 0 {
            return Err(GONE.into());
        }
        replace_folders(&transaction, id, folders)?;
        transaction.commit().map_err(|e| e.to_string())
    }

    /// Records why the last check failed, in Rhythm's own words.
    pub fn mail_record_error(&self, id: i64, message: &str) -> Result<(), String> {
        let updated = self
            .connection
            .execute(
                "UPDATE mail_accounts SET last_error=?2 WHERE id=?1",
                params![id, message],
            )
            .map_err(|e| e.to_string())?;
        if updated == 0 {
            return Err(GONE.into());
        }
        Ok(())
    }

    /// The opt-in sync every 15 minutes while Rhythm runs (default off).
    pub fn mail_auto_sync(&self) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT auto_sync FROM mail_preferences WHERE id=1",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    pub fn mail_set_auto_sync(&self, enabled: bool) -> Result<(), String> {
        self.connection
            .execute(
                "UPDATE mail_preferences SET auto_sync=?1 WHERE id=1",
                [enabled],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Mail deletes zero what they free (`secure_delete`), so a message that left
/// the window or an account that was removed leaves no bytes in the file,
/// and so none in a backup's copy of it (#586).
impl Store {
    /// `mail_reset_folder_inner` with freed pages zeroed.
    pub fn mail_reset_folder(&self, folder_id: i64, uid_validity: u32) -> Result<(), String> {
        self.securely(|| self.mail_reset_folder_inner(folder_id, uid_validity))
    }

    /// `mail_apply_window_inner` with freed pages zeroed.
    pub fn mail_apply_window(&self, folder_id: i64, window: &[Meta]) -> Result<usize, String> {
        self.securely(|| self.mail_apply_window_inner(folder_id, window))
    }

    /// `mail_remove_account_inner` with freed pages zeroed.
    pub fn mail_remove_account(&self, id: i64) -> Result<bool, String> {
        self.securely(|| self.mail_remove_account_inner(id))
    }

    /// `mail_record_check_inner` with freed pages zeroed.
    pub fn mail_record_check(&self, id: i64, folders: &[Folder]) -> Result<(), String> {
        self.securely(|| self.mail_record_check_inner(id, folders))
    }

    /// Runs `delete` with `secure_delete` on, then restores the setting.
    fn securely<T>(&self, delete: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let previous: i64 = self
            .connection
            .query_row("PRAGMA secure_delete", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        self.connection
            .execute_batch("PRAGMA secure_delete=ON")
            .map_err(|e| e.to_string())?;
        let result = delete();
        let restored = self
            .connection
            .execute_batch(&format!("PRAGMA secure_delete={previous}"))
            .map_err(|e| e.to_string());
        let value = result?;
        restored?;
        Ok(value)
    }

    /// Whether a folder still exists: a check may remove it while a sync
    /// runs.
    pub fn mail_folder_exists(&self, folder_id: i64) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM mail_folders WHERE id=?1)",
                [folder_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// Fills in the headers of a message stored from its metadata alone
    /// (its body did not arrive in time).
    pub fn mail_set_headers(
        &self,
        folder_id: i64,
        uid: u32,
        parsed: &Parsed,
    ) -> Result<(), String> {
        self.connection
            .execute(
                "UPDATE mail_messages SET message_id=?3,subject=?4,from_address=?5,
                   to_addresses=?6,sent_at=?7,cc_addresses=?8
                 WHERE folder_id=?1 AND uid=?2",
                params![
                    folder_id,
                    uid,
                    parsed.message_id,
                    parsed.subject,
                    parsed.from,
                    parsed.to,
                    parsed.sent_at,
                    parsed.cc
                ],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

pub(crate) const GONE: &str = "메일 계정을 찾을 수 없습니다.";
const MESSAGE_GONE: &str = "메일을 찾을 수 없습니다.";
const FOLDER_GONE: &str = "메일함을 찾을 수 없습니다.";

/// The columns `item` reads, with `m` the message and `f` its folder. The
/// body slice is much wider than a snippet: a mail can open with tracking
/// links hundreds of characters long, which `snippet` drops, and the words
/// after them must still fill the preview.
const ITEM_COLUMNS: &str = "m.id,f.account_id,m.folder_id,m.subject,m.from_address,m.sent_at,
   m.received_at,m.seen,m.flags,m.too_large,m.attachments<>'[]',substr(m.body_text,1,2000),
   m.opened";
const ITEM_COUNT: usize = 13;
const ITEM_FROM: &str = "FROM mail_messages m JOIN mail_folders f ON f.id=m.folder_id";

fn item(row: &rusqlite::Row<'_>) -> rusqlite::Result<MailMessageItem> {
    let flags: String = row.get(8)?;
    let start: String = row.get(11)?;
    Ok(MailMessageItem {
        id: row.get(0)?,
        account_id: row.get(1)?,
        folder_id: row.get(2)?,
        subject: row.get(3)?,
        from: row.get(4)?,
        sent_at: row.get(5)?,
        received_at: row.get(6)?,
        seen: row.get(7)?,
        opened: row.get(12)?,
        flagged: serde_json::from_str::<Vec<String>>(&flags)
            .unwrap_or_default()
            .iter()
            .any(|flag| flag.eq_ignore_ascii_case("\\Flagged")),
        too_large: row.get(9)?,
        has_attachments: row.get(10)?,
        snippet: snippet(&start),
    })
}

/// A list row's preview: the start of the plain text on one line, without
/// web addresses. Plain-text mail often spells out a link (`[https://…]`),
/// which says nothing in a one-line preview; the reader keeps the full text.
fn snippet(start: &str) -> String {
    start
        .split_whitespace()
        .map(without_url)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(SNIPPET_CHARS)
        .collect()
}

/// The word up to an `http://` or `https://` address, without the bracket
/// that opens it. An address has no spaces, so it runs to the word's end.
fn without_url(word: &str) -> &str {
    let lower = word.to_ascii_lowercase();
    match ["http://", "https://"]
        .iter()
        .filter_map(|scheme| lower.find(scheme))
        .min()
    {
        Some(at) => word[..at].trim_end_matches(['[', '<', '(']),
        None => word,
    }
}

fn flags_json(meta: &Meta) -> String {
    serde_json::to_string(&meta.flags).unwrap_or_else(|_| "[]".into())
}

/// Upserts `folders` by name and removes the account's other folders.
fn replace_folders(
    transaction: &rusqlite::Transaction<'_>,
    account: i64,
    folders: &[Folder],
) -> Result<(), String> {
    let run = || -> rusqlite::Result<()> {
        let listed: HashSet<&str> = folders.iter().map(|folder| folder.name.as_str()).collect();
        let stored: Vec<(i64, String)> = transaction
            .prepare("SELECT id,name FROM mail_folders WHERE account_id=?1")?
            .query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (id, name) in stored {
            if !listed.contains(name.as_str()) {
                transaction.execute("DELETE FROM mail_folders WHERE id=?1", [id])?;
            }
        }
        let mut upsert = transaction.prepare(
            "INSERT INTO mail_folders(account_id,name,delimiter,role,selectable)
             VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(account_id,name) DO UPDATE SET
               delimiter=excluded.delimiter,role=excluded.role,selectable=excluded.selectable",
        )?;
        for folder in folders {
            upsert.execute(params![
                account,
                folder.name,
                folder.delimiter,
                folder.role,
                folder.selectable
            ])?;
        }
        Ok(())
    };
    run().map_err(|e| e.to_string())
}
