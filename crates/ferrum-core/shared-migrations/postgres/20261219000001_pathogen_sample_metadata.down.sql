DROP INDEX IF EXISTS idx_pathogen_annotations_country;
DROP INDEX IF EXISTS idx_pathogen_annotations_collection_date;
ALTER TABLE pathogen_annotations DROP COLUMN IF EXISTS sample_type;
ALTER TABLE pathogen_annotations DROP COLUMN IF EXISTS host_taxon_id;
ALTER TABLE pathogen_annotations DROP COLUMN IF EXISTS host;
ALTER TABLE pathogen_annotations DROP COLUMN IF EXISTS country;
ALTER TABLE pathogen_annotations DROP COLUMN IF EXISTS collection_date;
