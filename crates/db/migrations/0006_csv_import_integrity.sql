-- Drop orphaned created_by values before adding the FK, then require that
-- csv_import_rows are unique per (import, row_index).
UPDATE metadata_csv_imports
SET created_by = NULL
WHERE created_by IS NOT NULL
  AND NOT EXISTS (
      SELECT 1 FROM metadata_users u WHERE u.id = created_by
  );

ALTER TABLE metadata_csv_imports
    DROP CONSTRAINT IF EXISTS metadata_csv_imports_created_by_fkey;

ALTER TABLE metadata_csv_imports
    ADD CONSTRAINT metadata_csv_imports_created_by_fkey
    FOREIGN KEY (created_by) REFERENCES metadata_users(id) ON DELETE SET NULL;

DELETE FROM metadata_csv_import_rows a
    USING metadata_csv_import_rows b
WHERE a.ctid > b.ctid
  AND a.import_id = b.import_id
  AND a.row_index = b.row_index;

ALTER TABLE metadata_csv_import_rows
    DROP CONSTRAINT IF EXISTS metadata_csv_import_rows_import_id_row_index_key;

ALTER TABLE metadata_csv_import_rows
    ADD CONSTRAINT metadata_csv_import_rows_import_id_row_index_key
    UNIQUE (import_id, row_index);
