DROP INDEX IF EXISTS idx_drs_objects_owner_team;
DROP INDEX IF EXISTS idx_drs_objects_owner_sub;
ALTER TABLE drs_objects DROP COLUMN owner_team;
ALTER TABLE drs_objects DROP COLUMN owner_sub;
