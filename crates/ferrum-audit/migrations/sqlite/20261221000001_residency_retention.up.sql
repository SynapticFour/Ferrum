-- D1: retention of the residency chain (see the postgres migration).
CREATE TABLE IF NOT EXISTS residency_audit_checkpoints (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    sealed_through_id  INTEGER NOT NULL,
    last_entry_hash    TEXT NOT NULL,
    entry_count        INTEGER NOT NULL,
    archive_name       TEXT NOT NULL,
    archive_sha256     TEXT NOT NULL,
    sealed_at          TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

DROP TRIGGER IF EXISTS residency_audit_no_delete;
CREATE TRIGGER residency_audit_no_delete
BEFORE DELETE ON residency_audit
WHEN NOT EXISTS (SELECT 1 FROM residency_audit_checkpoints WHERE OLD.id <= sealed_through_id)
BEGIN
  SELECT RAISE(ABORT, 'residency_audit is append-only');
END;

CREATE TRIGGER IF NOT EXISTS residency_checkpoints_no_update
BEFORE UPDATE ON residency_audit_checkpoints
BEGIN
  SELECT RAISE(ABORT, 'residency_audit_checkpoints is append-only');
END;

CREATE TRIGGER IF NOT EXISTS residency_checkpoints_no_delete
BEFORE DELETE ON residency_audit_checkpoints
BEGIN
  SELECT RAISE(ABORT, 'residency_audit_checkpoints is append-only');
END;
