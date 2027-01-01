-- Who submitted a task. Only that person and administrators see and cancel it. Tasks from
-- before this migration have no owner.
ALTER TABLE tes_tasks ADD COLUMN IF NOT EXISTS owner_sub TEXT;
CREATE INDEX IF NOT EXISTS idx_tes_tasks_owner_sub ON tes_tasks (owner_sub, created_at);
