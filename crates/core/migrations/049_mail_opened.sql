-- A message opened in Rhythm (#742, MAIL-3). Local only: never sent to the
-- server, and a sync's flag and window updates leave it as it is. It goes
-- with the message (window, UIDVALIDITY reset, account removal, backup strip).
ALTER TABLE mail_messages ADD COLUMN opened INTEGER NOT NULL DEFAULT 0
  CHECK(opened IN (0,1));
PRAGMA user_version=49;
