//! Mail accounts, their folders and the mail settings (`email` extension,
//! #586). No password, session or server text is stored; `last_error` holds
//! Rhythm's own Korean message.
use super::Store;
use crate::mail::session::{Folder, Role};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::HashSet;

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
    pub name: String,
    pub delimiter: Option<String>,
    pub role: Option<Role>,
    pub selectable: bool,
}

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
        account.folders = self
            .connection
            .prepare(
                "SELECT id,name,delimiter,role,selectable FROM mail_folders
                 WHERE account_id=?1 ORDER BY id",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([id], |row| {
                        Ok(MailFolder {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            delimiter: row.get(2)?,
                            role: row.get(3)?,
                            selectable: row.get(4)?,
                        })
                    })?
                    .collect::<Result<_, _>>()
            })
            .map_err(|e| e.to_string())?;
        Ok(Some(account))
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
    pub fn mail_remove_account(&self, id: i64) -> Result<bool, String> {
        self.connection
            .execute("DELETE FROM mail_accounts WHERE id=?1", [id])
            .map(|deleted| deleted == 1)
            .map_err(|e| e.to_string())
    }

    /// Records a check that logged in and listed `folders`: folders keep
    /// their sync state by name, gone ones are removed with their messages,
    /// and the last error clears.
    pub fn mail_record_check(&self, id: i64, folders: &[Folder]) -> Result<(), String> {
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

const GONE: &str = "메일 계정을 찾을 수 없습니다.";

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
