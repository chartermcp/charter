-- Drop orphaned created_by values. FK and UNIQUE (import_id, row_index) are
-- already on the CREATE TABLE in 0004 (SQLite cannot ALTER ADD CONSTRAINT).
-- No ctid-based duplicate purge — fresh SQLite DBs have no dupes.
UPDATE metadata_csv_imports
SET created_by = NULL
WHERE created_by IS NOT NULL
  AND NOT EXISTS (
      SELECT 1 FROM metadata_users u WHERE u.id = created_by
  );
