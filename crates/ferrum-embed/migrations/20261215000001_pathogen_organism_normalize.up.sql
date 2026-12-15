-- Pathogen organism names: one spelling per organism, optional NCBI Taxonomy ID.
-- Underscores become spaces ("Vibrio_cholerae" -> "Vibrio cholerae"). SQLite has no regex
-- replace; the gateway normalizes whitespace on every write, so only old rows need this.
-- Lookups compare LOWER(REPLACE(organism, '_', ' ')), so rows written past the gateway still match.

ALTER TABLE pathogen_annotations ADD COLUMN taxon_id INTEGER;

UPDATE pathogen_annotations
SET organism = TRIM(REPLACE(organism, '_', ' '))
WHERE organism <> TRIM(REPLACE(organism, '_', ' '));

CREATE INDEX IF NOT EXISTS idx_pathogen_annotations_organism_lower
    ON pathogen_annotations (LOWER(REPLACE(organism, '_', ' ')));
CREATE INDEX IF NOT EXISTS idx_pathogen_annotations_taxon
    ON pathogen_annotations (taxon_id);
