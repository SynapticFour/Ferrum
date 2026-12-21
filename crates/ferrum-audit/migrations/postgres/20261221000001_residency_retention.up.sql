-- D1: retention of the residency chain. An archived segment leaves a checkpoint here
-- (last id, last hash, archive file and its SHA-256); only rows a checkpoint covers may be
-- deleted, and checkpoints themselves are append-only.
CREATE TABLE IF NOT EXISTS residency_audit_checkpoints (
    id                 BIGSERIAL PRIMARY KEY,
    sealed_through_id  BIGINT NOT NULL,
    last_entry_hash    TEXT NOT NULL,
    entry_count        BIGINT NOT NULL,
    archive_name       TEXT NOT NULL,
    archive_sha256     TEXT NOT NULL,
    sealed_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE OR REPLACE FUNCTION residency_audit_deny_delete() RETURNS trigger AS $$
BEGIN
  IF EXISTS (SELECT 1 FROM residency_audit_checkpoints WHERE OLD.id <= sealed_through_id) THEN
    RETURN OLD;
  END IF;
  RAISE EXCEPTION 'residency_audit is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION residency_checkpoints_deny_change() RETURNS trigger AS $$
BEGIN
  RAISE EXCEPTION 'residency_audit_checkpoints is append-only';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS residency_checkpoints_no_change ON residency_audit_checkpoints;
CREATE TRIGGER residency_checkpoints_no_change
BEFORE UPDATE OR DELETE ON residency_audit_checkpoints
FOR EACH ROW EXECUTE FUNCTION residency_checkpoints_deny_change();
