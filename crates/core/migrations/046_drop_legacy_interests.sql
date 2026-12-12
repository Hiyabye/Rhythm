-- The v1 app kept the user's interests as one comma-separated text in
-- `settings.interests`. Migration 004 imported its terms into
-- `personalization_interests` and kept the text only so that it could be
-- read again; nothing has read it since, and v1/v2 are no longer supported
-- (user decision, 2026-12-12, #631). The structured interests stay.
ALTER TABLE settings DROP COLUMN interests;
PRAGMA user_version=46;
