-- Cc recipients of a mail (#742, MAIL-9). Stored and shown beside To with
-- the same bounded length; it never enters the search index or any notice
-- query. Existing messages have no stored Cc.
ALTER TABLE mail_messages ADD COLUMN cc_addresses TEXT NOT NULL DEFAULT '';
PRAGMA user_version=53;
