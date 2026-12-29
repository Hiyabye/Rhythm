-- The skipped notice's title as its listing showed it, so the status popover
-- can name the notice instead of its number (#742). Earlier rows keep an
-- empty title and are named by their number.
ALTER TABLE skipped_articles ADD COLUMN title TEXT NOT NULL DEFAULT '';
PRAGMA user_version=50;
