DROP TRIGGER IF EXISTS residency_checkpoints_no_change ON residency_audit_checkpoints;
DROP FUNCTION IF EXISTS residency_checkpoints_deny_change();
CREATE OR REPLACE FUNCTION residency_audit_deny_delete() RETURNS trigger AS $$
BEGIN
  RAISE EXCEPTION 'residency_audit is append-only';
END;
$$ LANGUAGE plpgsql;
DROP TABLE IF EXISTS residency_audit_checkpoints;
