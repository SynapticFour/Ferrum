DROP TRIGGER IF EXISTS residency_checkpoints_no_delete;
DROP TRIGGER IF EXISTS residency_checkpoints_no_update;
DROP TRIGGER IF EXISTS residency_audit_no_delete;
CREATE TRIGGER residency_audit_no_delete
BEFORE DELETE ON residency_audit
BEGIN
  SELECT RAISE(ABORT, 'residency_audit is append-only');
END;
DROP TABLE IF EXISTS residency_audit_checkpoints;
