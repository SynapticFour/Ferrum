-- One server key id per stored file. NULL keeps the configured master key.

ALTER TABLE storage_references ADD COLUMN IF NOT EXISTS crypt4gh_key_id TEXT;
