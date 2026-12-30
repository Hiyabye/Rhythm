-- The university profile field is gone (#742 SET-12): it matched every
-- notice. Clear the value older profiles stored; the column stays unused so
-- the schema change is data-only and older backups still restore.
UPDATE personalization_profile SET university='';
PRAGMA user_version=52;
