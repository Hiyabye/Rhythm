-- User-made D-day countdowns (#785). `target_day` is a local calendar date the
-- user picked (`YYYY-MM-DD`), never a UTC instant; title and date never leave
-- this device. A missing extension_preferences row reads as off, so the dday
-- extension starts off on every profile.
CREATE TABLE countdowns(
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,
  target_day TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX countdowns_target_day ON countdowns(target_day, id);
PRAGMA user_version=54;
