-- Registering a stored file asks which objects already use it.
CREATE INDEX IF NOT EXISTS idx_storage_references_key ON storage_references (storage_key);
