-- The `email` extension (#586). Mail stays in its own tables: it never joins
-- the notice archive, its search, AI, ranking or notice dates. Passwords live
-- only in the OS credential store, never here. No `extension_preferences` row:
-- a missing row reads as off on every profile.
CREATE TABLE mail_accounts(
  id INTEGER PRIMARY KEY,
  preset TEXT NOT NULL CHECK(preset IN ('naver','daum','gmail','sogang')),
  -- The full address in lower case: the IMAP user name and keychain account.
  address TEXT NOT NULL CHECK(length(address) BETWEEN 3 AND 254),
  created_at TEXT NOT NULL,
  -- The last login and folder list that succeeded, and the last message sync.
  checked_at TEXT,
  synced_at TEXT,
  -- The Korean message of the last failed check or sync; NULL after a success.
  last_error TEXT,
  UNIQUE(preset, address)
);
CREATE TABLE mail_folders(
  id INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES mail_accounts(id) ON DELETE CASCADE,
  -- The name as the server sends it (modified UTF-7), which EXAMINE takes;
  -- LIST entries longer than 1,024 bytes are skipped before they get here.
  name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 1024),
  delimiter TEXT CHECK(delimiter IS NULL OR length(delimiter) <= 1024),
  -- `inbox` for INBOX, otherwise only an RFC 6154 SPECIAL-USE attribute.
  role TEXT CHECK(role IN ('inbox','all','archive','drafts','flagged','junk','sent','trash')),
  selectable INTEGER NOT NULL CHECK(selectable IN (0,1)),
  -- Incremental sync state: a new UIDVALIDITY invalidates every stored UID.
  uid_validity INTEGER,
  last_uid INTEGER NOT NULL DEFAULT 0 CHECK(last_uid >= 0),
  UNIQUE(account_id, name)
);
CREATE TABLE mail_messages(
  id INTEGER PRIMARY KEY,
  folder_id INTEGER NOT NULL REFERENCES mail_folders(id) ON DELETE CASCADE,
  uid INTEGER NOT NULL CHECK(uid > 0),
  message_id TEXT,
  subject TEXT NOT NULL DEFAULT '',
  from_address TEXT NOT NULL DEFAULT '',
  to_addresses TEXT NOT NULL DEFAULT '',
  -- The Date header and the server's INTERNALDATE, UTC RFC 3339.
  sent_at TEXT,
  received_at TEXT NOT NULL,
  -- Every IMAP flag as a JSON array; `seen` mirrors \Seen for queries.
  flags TEXT NOT NULL DEFAULT '[]',
  seen INTEGER NOT NULL DEFAULT 0 CHECK(seen IN (0,1)),
  size INTEGER NOT NULL DEFAULT 0 CHECK(size >= 0),
  body_text TEXT NOT NULL DEFAULT '',
  -- Sanitized HTML only, never the original.
  body_html TEXT,
  -- Listed attachments (name, type, size) as JSON; files are not downloaded.
  attachments TEXT NOT NULL DEFAULT '[]',
  -- The message was over the size cap, so only its headers are stored.
  too_large INTEGER NOT NULL DEFAULT 0 CHECK(too_large IN (0,1)),
  UNIQUE(folder_id, uid)
);
CREATE INDEX mail_messages_received ON mail_messages(folder_id, received_at);
-- Mail-only search, kept in step like `documents_fts`; never part of 검색.
CREATE VIRTUAL TABLE mail_messages_fts USING fts5(subject,from_address,body_text,content='mail_messages',content_rowid='id',tokenize='trigram');
CREATE TRIGGER mail_messages_ai AFTER INSERT ON mail_messages BEGIN
 INSERT INTO mail_messages_fts(rowid,subject,from_address,body_text) VALUES(new.id,new.subject,new.from_address,new.body_text);
END;
CREATE TRIGGER mail_messages_ad AFTER DELETE ON mail_messages BEGIN
 INSERT INTO mail_messages_fts(mail_messages_fts,rowid,subject,from_address,body_text) VALUES('delete',old.id,old.subject,old.from_address,old.body_text);
END;
CREATE TRIGGER mail_messages_au AFTER UPDATE OF subject,from_address,body_text ON mail_messages BEGIN
 INSERT INTO mail_messages_fts(mail_messages_fts,rowid,subject,from_address,body_text) VALUES('delete',old.id,old.subject,old.from_address,old.body_text);
 INSERT INTO mail_messages_fts(rowid,subject,from_address,body_text) VALUES(new.id,new.subject,new.from_address,new.body_text);
END;
-- One global switch: sync every 15 minutes while Rhythm runs (default off).
CREATE TABLE mail_preferences(
  id INTEGER PRIMARY KEY CHECK(id=1),
  auto_sync INTEGER NOT NULL DEFAULT 0 CHECK(auto_sync IN (0,1))
);
INSERT INTO mail_preferences(id,auto_sync) VALUES(1,0);
PRAGMA user_version=47;
