-- Count-only new-mail notifications (#723). `notify` is the 새 메일 알림
-- switch (default off). `window_synced` marks a folder whose window was stored
-- in full at least once since its UIDVALIDITY last changed: only mail that
-- arrives after that is new. The queue holds only message ids that the automatic
-- sync found new and unread in INBOX, never mail text; it is cleared at every
-- launch. Attempts share the notification rate window; tokens are hashed,
-- expiring, one-use click capabilities that open the 메일 page.
ALTER TABLE mail_preferences ADD COLUMN notify INTEGER NOT NULL DEFAULT 0
  CHECK(notify IN (0,1));
ALTER TABLE mail_folders ADD COLUMN window_synced INTEGER NOT NULL DEFAULT 0
  CHECK(window_synced IN (0,1));
CREATE TABLE mail_notification_queue(
  message_id INTEGER PRIMARY KEY REFERENCES mail_messages(id) ON DELETE CASCADE,
  queued_at TEXT NOT NULL
);
CREATE TABLE mail_notification_attempts(
  id INTEGER PRIMARY KEY,
  attempted_at TEXT NOT NULL
);
CREATE INDEX mail_notification_attempts_window ON mail_notification_attempts(attempted_at);
CREATE TABLE mail_notification_tokens(
  token_hash TEXT PRIMARY KEY CHECK(length(token_hash)=64),
  expires_at TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX mail_notification_tokens_expiry ON mail_notification_tokens(expires_at);
PRAGMA user_version=48;
