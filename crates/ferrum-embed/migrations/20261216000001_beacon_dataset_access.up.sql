-- Beacon dataset access level (F11): who may see a dataset's records in Beacon answers.
-- public: anyone. registered: any signed-in user. controlled: a ControlledAccessGrants visa
-- for the dataset id, a Ferrum admin, or an emergency recipient under an active Outbreak Mode
-- policy for the queried organism. Existing datasets stay public.
ALTER TABLE beacon_datasets ADD COLUMN access_level TEXT NOT NULL DEFAULT 'public'
    CHECK (access_level IN ('public', 'registered', 'controlled'));
