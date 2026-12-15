-- Pathogen organism names: one spelling per organism, optional NCBI Taxonomy ID.
-- Underscores become spaces and whitespace runs collapse ("Vibrio_cholerae" -> "Vibrio cholerae").
-- Lookups compare LOWER(REPLACE(organism, '_', ' ')), so rows written past the gateway still match.

ALTER TABLE pathogen_annotations ADD COLUMN IF NOT EXISTS taxon_id BIGINT;

UPDATE pathogen_annotations
SET organism = BTRIM(REGEXP_REPLACE(REPLACE(organism, '_', ' '), '\s+', ' ', 'g'))
WHERE organism <> BTRIM(REGEXP_REPLACE(REPLACE(organism, '_', ' '), '\s+', ' ', 'g'));

CREATE INDEX IF NOT EXISTS idx_pathogen_annotations_organism_lower
    ON pathogen_annotations (LOWER(REPLACE(organism, '_', ' ')));
CREATE INDEX IF NOT EXISTS idx_pathogen_annotations_taxon
    ON pathogen_annotations (taxon_id);
