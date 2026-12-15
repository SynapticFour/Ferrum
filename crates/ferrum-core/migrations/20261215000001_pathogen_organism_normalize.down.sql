DROP INDEX IF EXISTS idx_pathogen_annotations_taxon;
DROP INDEX IF EXISTS idx_pathogen_annotations_organism_lower;
ALTER TABLE pathogen_annotations DROP COLUMN IF EXISTS taxon_id;
