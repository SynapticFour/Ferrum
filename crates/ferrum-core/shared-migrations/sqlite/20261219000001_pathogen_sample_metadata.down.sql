DROP INDEX IF EXISTS idx_pathogen_annotations_country;
DROP INDEX IF EXISTS idx_pathogen_annotations_collection_date;
ALTER TABLE pathogen_annotations DROP COLUMN sample_type;
ALTER TABLE pathogen_annotations DROP COLUMN host_taxon_id;
ALTER TABLE pathogen_annotations DROP COLUMN host;
ALTER TABLE pathogen_annotations DROP COLUMN country;
ALTER TABLE pathogen_annotations DROP COLUMN collection_date;
