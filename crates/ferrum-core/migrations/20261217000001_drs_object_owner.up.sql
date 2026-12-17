-- Who created a DRS object (ADR-043 step 5). owner_sub is the creator's subject;
-- owner_team is the team an owner-isolation policy derived from the creator's token
-- (BRA isolation modes user / team / open). Existing objects have no owner.
ALTER TABLE drs_objects ADD COLUMN owner_sub TEXT;
ALTER TABLE drs_objects ADD COLUMN owner_team TEXT;
CREATE INDEX IF NOT EXISTS idx_drs_objects_owner_sub ON drs_objects (owner_sub);
CREATE INDEX IF NOT EXISTS idx_drs_objects_owner_team ON drs_objects (owner_team);
