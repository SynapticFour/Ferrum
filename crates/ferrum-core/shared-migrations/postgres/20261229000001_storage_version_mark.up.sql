-- What the storage said about a registered object when it was registered (modification time
-- or ETag). NULL for objects Ferrum stored itself and for rows from before this migration.
ALTER TABLE storage_references ADD COLUMN IF NOT EXISTS version_mark TEXT;
