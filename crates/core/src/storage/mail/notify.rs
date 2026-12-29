//! Count-only new-mail notifications (#723). The automatic sync queues the
//! ids of new unread INBOX mail (`mail_insert_new_messages`); the scheduler
//! reserves one notification for whatever of it is still there and unread
//! ([`Store::mail_notification_reserve`]). Only ids and times are stored here,
//! never mail text, and the notification says only how many.
use super::super::{is_sha256_hex, proactive, token_digest, Store};
use crate::extensions::EMAIL;
use rusqlite::{params, OptionalExtension};

/// Click tokens kept at once; a full set holds the next notification back
/// until one expires. Automatic syncs come every 15 minutes, so a day's
/// tokens stay well below it.
const MAX_TOKENS: i64 = 128;
/// How long a click on a new-mail notification still opens the 메일 page.
const TOKEN_SECONDS: i64 = 24 * 60 * 60;

impl Store {
    /// The 새 메일 알림 switch (default off).
    pub fn mail_notify(&self) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT notify FROM mail_preferences WHERE id=1",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// Turning it off drops the queued mail and every click token.
    pub fn mail_set_notify(&self, enabled: bool) -> Result<(), String> {
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        transaction
            .execute(
                "UPDATE mail_preferences SET notify=?1 WHERE id=1",
                [enabled],
            )
            .map_err(|e| e.to_string())?;
        if !enabled {
            transaction
                .execute_batch(
                    "DELETE FROM mail_notification_queue; DELETE FROM mail_notification_tokens;",
                )
                .map_err(|e| e.to_string())?;
        }
        transaction.commit().map_err(|e| e.to_string())
    }

    /// Whether new mail may be announced now: `email`, the 새 메일 알림
    /// switch and the effective global notifications switch (which needs
    /// `proactive`) are all on.
    pub(crate) fn mail_notifications_allowed(&self) -> Result<bool, String> {
        Ok(self.enabled(EMAIL)?
            && self.mail_notify()?
            && self.proactive_effective_settings()?.notifications_enabled)
    }

    /// Whether `folder_id` is an INBOX (`role = 'inbox'`, which the folder
    /// list gives the name RFC 3501 reserves).
    pub(super) fn mail_is_inbox(&self, folder_id: i64) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT role IS 'inbox' FROM mail_folders WHERE id=?1",
                [folder_id],
                |row| row.get(0),
            )
            .optional()
            .map(|inbox| inbox.unwrap_or(false))
            .map_err(|e| e.to_string())
    }

    /// Whether anything is queued while it may be announced: the scheduler's
    /// cheap check before it asks the OS for authorization. Queued mail read
    /// since still counts here, so the reservation drops it.
    pub fn mail_notification_pending(&self) -> Result<bool, String> {
        if !self.mail_notifications_allowed()? {
            return Ok(false);
        }
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM mail_notification_queue)",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// How many queued messages are still stored and unread: not seen on the
    /// server and not opened in Rhythm.
    pub(crate) fn mail_notification_unread(&self) -> Result<u32, String> {
        self.connection
            .query_row(
                "SELECT COUNT(*) FROM mail_notification_queue q
                 JOIN mail_messages m ON m.id=q.message_id
                 WHERE m.seen=0 AND m.opened=0",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// The final check before the OS handoff, under the same Store boundary.
    /// Quiet hours, the shared three-per-ten-minutes limit and a full token
    /// set hold the queue back for a later pass (`None`). Otherwise it counts
    /// the queued mail that is still stored and unread: with none the queue
    /// is dropped (`None`); with some it records the attempt and the click
    /// token and empties the queue, all in one transaction, and returns the
    /// count. Queued mail that is no longer unread goes with it: read on the
    /// server or opened in Rhythm, it is not new mail any more.
    pub fn mail_notification_reserve(&self, token: &str) -> Result<Option<u32>, String> {
        if !is_sha256_hex(token) {
            return Err("알림 활성화 정보가 올바르지 않습니다.".into());
        }
        if !self.mail_notifications_allowed()?
            || self
                .proactive_effective_settings()?
                .quiet_hours
                .contains(self.proactive_local_minutes()?)
        {
            return Ok(None);
        }
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let watermark = proactive::advance_delivery_clock(&transaction)?;
        transaction
            .execute(
                "DELETE FROM mail_notification_tokens WHERE expires_at<=?1",
                [&watermark],
            )
            .map_err(|e| e.to_string())?;
        let tokens: i64 = transaction
            .query_row("SELECT COUNT(*) FROM mail_notification_tokens", [], |row| {
                row.get(0)
            })
            .map_err(|e| e.to_string())?;
        if tokens >= MAX_TOKENS
            || proactive::delivery_attempt_count(&transaction, &watermark, 600)?
                >= i64::from(proactive::MAX_DELIVERY_ATTEMPTS)
        {
            transaction.commit().map_err(|e| e.to_string())?;
            return Ok(None);
        }
        let count = self.mail_notification_unread()?;
        transaction
            .execute("DELETE FROM mail_notification_queue", [])
            .map_err(|e| e.to_string())?;
        if count == 0 {
            transaction.commit().map_err(|e| e.to_string())?;
            return Ok(None);
        }
        transaction
            .execute(
                "INSERT INTO mail_notification_tokens(token_hash,expires_at,created_at)
                 VALUES(?1,strftime('%Y-%m-%dT%H:%M:%fZ',?2,?3),?2)",
                params![
                    token_digest(token),
                    watermark,
                    format!("+{TOKEN_SECONDS} seconds")
                ],
            )
            .map_err(|e| e.to_string())?;
        transaction
            .execute(
                "INSERT INTO mail_notification_attempts(attempted_at) VALUES(?1)",
                [&watermark],
            )
            .map_err(|e| e.to_string())?;
        transaction.commit().map_err(|e| e.to_string())?;
        Ok(Some(count))
    }

    /// A clicked new-mail notification's one-use token: `true` when it was
    /// known and unexpired and `email` is still on.
    pub fn mail_notification_consume(&self, token: &str) -> Result<bool, String> {
        if !is_sha256_hex(token) {
            return Ok(false);
        }
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let watermark = proactive::advance_delivery_clock(&transaction)?;
        transaction
            .execute(
                "DELETE FROM mail_notification_tokens WHERE expires_at<=?1",
                [&watermark],
            )
            .map_err(|e| e.to_string())?;
        let known = transaction
            .execute(
                "DELETE FROM mail_notification_tokens WHERE token_hash=?1",
                [token_digest(token)],
            )
            .map_err(|e| e.to_string())?
            == 1;
        let allowed = self.enabled(EMAIL)?;
        transaction.commit().map_err(|e| e.to_string())?;
        Ok(known && allowed)
    }

    /// Drops the mail waiting to be announced: nothing held carries over to
    /// the next launch. Click tokens stay, so a notification clicked while
    /// Rhythm was closed still opens the 메일 page.
    pub(crate) fn mail_notification_clear_queue(&self) -> Result<(), String> {
        self.connection
            .execute("DELETE FROM mail_notification_queue", [])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The queued message ids, oldest first, for tests.
    #[cfg(test)]
    pub(crate) fn mail_notification_queue(&self) -> Result<Vec<i64>, String> {
        self.connection
            .prepare("SELECT message_id FROM mail_notification_queue ORDER BY message_id")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get(0))?
                    .collect::<Result<_, _>>()
            })
            .map_err(|e| e.to_string())
    }

    /// How many click tokens are stored, for tests.
    #[cfg(test)]
    pub(crate) fn mail_notification_token_count(&self) -> Result<i64, String> {
        self.connection
            .query_row("SELECT COUNT(*) FROM mail_notification_tokens", [], |row| {
                row.get(0)
            })
            .map_err(|e| e.to_string())
    }
}
