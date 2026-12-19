-- F1: sample metadata of a pathogen annotation, searchable through Beacon filters.
-- collection_date: ISO 8601 day (YYYY-MM-DD); country: ISO 3166-1 alpha-2 (upper case);
-- host: organism name (normalized like organism) and optional NCBI Taxonomy ID;
-- sample_type: lower case (e.g. stool, blood, environmental water).
ALTER TABLE pathogen_annotations ADD COLUMN IF NOT EXISTS collection_date TEXT;
ALTER TABLE pathogen_annotations ADD COLUMN IF NOT EXISTS country TEXT;
ALTER TABLE pathogen_annotations ADD COLUMN IF NOT EXISTS host TEXT;
ALTER TABLE pathogen_annotations ADD COLUMN IF NOT EXISTS host_taxon_id BIGINT;
ALTER TABLE pathogen_annotations ADD COLUMN IF NOT EXISTS sample_type TEXT;
CREATE INDEX IF NOT EXISTS idx_pathogen_annotations_collection_date
    ON pathogen_annotations (collection_date);
CREATE INDEX IF NOT EXISTS idx_pathogen_annotations_country
    ON pathogen_annotations (country);
