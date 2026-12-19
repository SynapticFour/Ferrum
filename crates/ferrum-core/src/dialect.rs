// SPDX-License-Identifier: Apache-2.0
//! Portable SQL fragments for PostgreSQL and SQLite.

use crate::pool::DbDialect;

/// Current timestamp expression.
pub fn now(d: DbDialect) -> &'static str {
    match d {
        DbDialect::Postgres => "NOW()",
        DbDialect::Sqlite => "datetime('now')",
    }
}

/// Empty JSON array default for aliases / headers columns.
pub fn empty_json_array(d: DbDialect) -> &'static str {
    match d {
        DbDialect::Postgres => "'[]'::jsonb",
        DbDialect::Sqlite => "'[]'",
    }
}

/// Lookup DRS object id by alias value.
pub fn sql_alias_lookup(d: DbDialect) -> &'static str {
    match d {
        DbDialect::Postgres => {
            "SELECT id FROM drs_objects WHERE aliases @> jsonb_build_array($1::text) LIMIT 1"
        }
        DbDialect::Sqlite => {
            "SELECT id FROM drs_objects WHERE EXISTS (SELECT 1 FROM json_each(aliases) WHERE value = $1) LIMIT 1"
        }
    }
}

/// INSERT drs_objects with dialect-specific JSON default.
pub fn sql_insert_drs_object(d: DbDialect) -> String {
    let empty = empty_json_array(d);
    let null_json = match d {
        DbDialect::Postgres => "NULL::jsonb",
        DbDialect::Sqlite => "NULL",
    };
    let is_bundle_false = match d {
        DbDialect::Postgres => "FALSE",
        DbDialect::Sqlite => "0",
    };
    format!(
        "INSERT INTO drs_objects (id, name, description, version, mime_type, size, is_bundle, aliases, workspace_id, ont_metrics, gisaid_metadata, metadata_ref)
         VALUES ($1, $2, $3, NULL, $4, $5, {is_bundle_false}, COALESCE($6, {empty}), $7, COALESCE($8, {null_json}), COALESCE($9, {null_json}), $10)"
    )
}

/// Count pathogen annotations matching optional filters.
///
/// Binds: `$1` organism (normalized; compared case-insensitively, stored `_` read as space), `$2` AMR gene, `$3` serotype,
/// `$4` minimum Q-score, `$5` NCBI Taxonomy ID, `$6` visible datasets (JSON array). Sample
/// metadata (F1): `$7` / `$8` first / last collection date (`YYYY-MM-DD`, inclusive), `$9`
/// country (ISO 3166-1 alpha-2), `$10` host name, `$11` host NCBI Taxonomy ID, `$12` sample
/// type. See [`crate::organism::OrganismFilter`].
pub fn sql_pathogen_count(d: DbDialect) -> String {
    let count_expr = match d {
        DbDialect::Postgres => "COUNT(*)::bigint",
        DbDialect::Sqlite => "COUNT(*)",
    };
    let amr_contains = match d {
        DbDialect::Postgres => "($2::text IS NULL OR amr_genes @> to_jsonb(ARRAY[$2::text]))",
        DbDialect::Sqlite => {
            "($2 IS NULL OR EXISTS (SELECT 1 FROM json_each(amr_genes) WHERE value = $2))"
        }
    };
    let serotype_clause = match d {
        DbDialect::Postgres => "($3::text IS NULL OR serotype = $3)",
        DbDialect::Sqlite => "($3 IS NULL OR serotype = $3)",
    };
    let qscore_clause = match d {
        DbDialect::Postgres => "($4::double precision IS NULL OR ont_qscore_min >= $4)",
        DbDialect::Sqlite => "($4 IS NULL OR ont_qscore_min >= $4)",
    };
    let organism_clause = match d {
        DbDialect::Postgres => {
            "($1::text IS NULL OR LOWER(REPLACE(organism, '_', ' ')) = LOWER($1))"
        }
        DbDialect::Sqlite => "($1 IS NULL OR LOWER(REPLACE(organism, '_', ' ')) = LOWER($1))",
    };
    let taxon_clause = match d {
        DbDialect::Postgres => "($5::bigint IS NULL OR taxon_id = $5)",
        DbDialect::Sqlite => "($5 IS NULL OR taxon_id = $5)",
    };
    let dataset_clause = pathogen_visible_datasets(d);
    format!(
        "SELECT {count_expr} FROM pathogen_annotations
         WHERE {organism_clause}
           AND {taxon_clause}
           AND {amr_contains}
           AND {serotype_clause}
           AND {qscore_clause}
           AND {dataset_clause}
           AND {sample}",
        sample = pathogen_sample_clauses(d),
    )
}

/// Sample-metadata conditions (F1), binds `$7`..`$12` (see [`sql_pathogen_count`]). A row
/// without the value never matches a filter on it.
fn pathogen_sample_clauses(d: DbDialect) -> &'static str {
    match d {
        DbDialect::Postgres => {
            "($7::text IS NULL OR collection_date >= $7)
           AND ($8::text IS NULL OR collection_date <= $8)
           AND ($9::text IS NULL OR country = $9)
           AND ($10::text IS NULL OR LOWER(REPLACE(host, '_', ' ')) = LOWER($10))
           AND ($11::bigint IS NULL OR host_taxon_id = $11)
           AND ($12::text IS NULL OR sample_type = $12)"
        }
        DbDialect::Sqlite => {
            "($7 IS NULL OR collection_date >= $7)
           AND ($8 IS NULL OR collection_date <= $8)
           AND ($9 IS NULL OR country = $9)
           AND ($10 IS NULL OR LOWER(REPLACE(host, '_', ' ')) = LOWER($10))
           AND ($11 IS NULL OR host_taxon_id = $11)
           AND ($12 IS NULL OR sample_type = $12)"
        }
    }
}

/// Dataset visibility for pathogen queries (F11). `$6` is a JSON array of the dataset ids the
/// requester may see; annotations without a dataset are public.
fn pathogen_visible_datasets(d: DbDialect) -> &'static str {
    match d {
        DbDialect::Postgres => {
            "(dataset_id IS NULL OR dataset_id IN (SELECT jsonb_array_elements_text($6::jsonb)))"
        }
        DbDialect::Sqlite => {
            "(dataset_id IS NULL OR dataset_id IN (SELECT value FROM json_each($6)))"
        }
    }
}

/// Pathogen existence check (returns boolean).
pub fn sql_pathogen_exists(d: DbDialect) -> String {
    let amr_contains = match d {
        DbDialect::Postgres => "($2::text IS NULL OR amr_genes @> to_jsonb(ARRAY[$2::text]))",
        DbDialect::Sqlite => {
            "($2 IS NULL OR EXISTS (SELECT 1 FROM json_each(amr_genes) WHERE value = $2))"
        }
    };
    let serotype_clause = match d {
        DbDialect::Postgres => "($3::text IS NULL OR serotype = $3)",
        DbDialect::Sqlite => "($3 IS NULL OR serotype = $3)",
    };
    let qscore_clause = match d {
        DbDialect::Postgres => "($4::double precision IS NULL OR ont_qscore_min >= $4)",
        DbDialect::Sqlite => "($4 IS NULL OR ont_qscore_min >= $4)",
    };
    let organism_clause = match d {
        DbDialect::Postgres => {
            "($1::text IS NULL OR LOWER(REPLACE(organism, '_', ' ')) = LOWER($1))"
        }
        DbDialect::Sqlite => "($1 IS NULL OR LOWER(REPLACE(organism, '_', ' ')) = LOWER($1))",
    };
    let taxon_clause = match d {
        DbDialect::Postgres => "($5::bigint IS NULL OR taxon_id = $5)",
        DbDialect::Sqlite => "($5 IS NULL OR taxon_id = $5)",
    };
    let dataset_clause = pathogen_visible_datasets(d);
    format!(
        "SELECT EXISTS (
            SELECT 1 FROM pathogen_annotations
            WHERE {organism_clause}
              AND {taxon_clause}
              AND {amr_contains}
              AND {serotype_clause}
              AND {qscore_clause}
              AND {dataset_clause}
              AND {sample}
         )",
        sample = pathogen_sample_clauses(d),
    )
}

/// List DRS objects with optional filters.
pub fn sql_list_objects(d: DbDialect) -> String {
    let null_text = match d {
        DbDialect::Postgres => "$1::text IS NULL",
        DbDialect::Sqlite => "$1 IS NULL",
    };
    let null_bigint = |n: &str| match d {
        DbDialect::Postgres => format!("${n}::bigint IS NULL"),
        DbDialect::Sqlite => format!("${n} IS NULL"),
    };
    let null_ws = match d {
        DbDialect::Postgres => "$6::text IS NULL",
        DbDialect::Sqlite => "$6 IS NULL",
    };
    format!(
        "SELECT id, name, description, created_time, updated_time, version, mime_type, size, is_bundle, aliases, dataset_id, workspace_id
         FROM drs_objects
         WHERE ({null_text} OR mime_type = $1)
           AND ({min} OR size >= $2)
           AND ({max} OR size <= $3)
           AND ({null_ws} OR workspace_id = $6)
         ORDER BY created_time DESC LIMIT $4 OFFSET $5",
        min = null_bigint("2"),
        max = null_bigint("3"),
    )
}

/// INSERT drs_access_methods with empty headers default.
pub fn sql_insert_access_method(d: DbDialect) -> String {
    let empty = empty_json_array(d);
    format!(
        "INSERT INTO drs_access_methods (object_id, type, access_id, access_url, headers) VALUES ($1, 'https', $2, $3, {empty})"
    )
}

/// UPDATE drs_objects admin patch.
pub fn sql_update_drs_object(d: DbDialect) -> String {
    let now = now(d);
    format!(
        "UPDATE drs_objects SET updated_time = {now}, name = COALESCE($2, name), description = COALESCE($3, description),
         mime_type = COALESCE($4, mime_type), size = COALESCE($5, size), aliases = COALESCE($6, aliases) WHERE id = $1"
    )
}

/// UPDATE ingest job success.
pub fn sql_ingest_job_succeeded(d: DbDialect) -> String {
    let now = now(d);
    format!(
        "UPDATE drs_ingest_jobs SET status = 'succeeded', result_json = $2, error_json = NULL, updated_at = {now} WHERE id = $1"
    )
}

/// Paginated bundle contents listing.
pub fn sql_list_bundle_contents_page(d: DbDialect) -> String {
    let null_cursor = match d {
        DbDialect::Postgres => "$2::text IS NULL",
        DbDialect::Sqlite => "$2 IS NULL",
    };
    let cmp = match d {
        DbDialect::Postgres => "c.object_id > $2::text",
        DbDialect::Sqlite => "c.object_id > $2",
    };
    format!(
        "SELECT c.object_id, c.name, c.drs_uri
         FROM drs_bundle_contents c
         WHERE c.bundle_id = $1
           AND ({null_cursor} OR {cmp})
         ORDER BY c.object_id
         LIMIT $3"
    )
}

/// UPDATE ingest job failed.
pub fn sql_ingest_job_failed(d: DbDialect) -> String {
    let now = now(d);
    format!(
        "UPDATE drs_ingest_jobs SET status = 'failed', error_json = $2, updated_at = {now} WHERE id = $1"
    )
}

/// Beacon variant exists — coordinate match with optional alleles.
pub fn sql_beacon_variant_exists_exact(d: DbDialect) -> String {
    let chrom = chromosome_in_clause(d, "$2");
    format!(
        "SELECT EXISTS(SELECT 1 FROM beacon_variants \
         WHERE dataset_id = $1 \
         AND {chrom} \
         AND start <= $3 \
         AND \"end\" >= $4 \
         AND reference = $5 \
         AND alternate = $6 \
         LIMIT 1)"
    )
}

pub fn sql_beacon_variant_exists_coord(d: DbDialect) -> String {
    let chrom = chromosome_in_clause(d, "$2");
    format!(
        "SELECT EXISTS(SELECT 1 FROM beacon_variants \
         WHERE dataset_id = $1 \
         AND {chrom} \
         AND start <= $3 \
         AND \"end\" >= $4 \
         LIMIT 1)"
    )
}

pub fn sql_beacon_variant_count_exact(d: DbDialect) -> String {
    let chrom = chromosome_in_clause(d, "$2");
    let count = match d {
        DbDialect::Postgres => "COUNT(*)::bigint",
        DbDialect::Sqlite => "COUNT(*)",
    };
    format!(
        "SELECT {count} FROM beacon_variants \
         WHERE dataset_id = $1 \
         AND {chrom} \
         AND start <= $3 \
         AND \"end\" >= $4 \
         AND reference = $5 \
         AND alternate = $6"
    )
}

pub fn sql_beacon_variant_count_coord(d: DbDialect) -> String {
    let chrom = chromosome_in_clause(d, "$2");
    let count = match d {
        DbDialect::Postgres => "COUNT(*)::bigint",
        DbDialect::Sqlite => "COUNT(*)",
    };
    format!(
        "SELECT {count} FROM beacon_variants \
         WHERE dataset_id = $1 \
         AND {chrom} \
         AND start <= $3 \
         AND \"end\" >= $4"
    )
}

fn chromosome_in_clause(d: DbDialect, param: &str) -> String {
    match d {
        DbDialect::Postgres => format!("chromosome = ANY({param})"),
        DbDialect::Sqlite => format!("chromosome IN (SELECT value FROM json_each({param}))"),
    }
}

pub fn sql_beacon_variant_match_ids(d: DbDialect) -> String {
    let chrom = chromosome_in_clause(d, "$2");
    let id_cast = match d {
        DbDialect::Postgres => "id::bigint",
        DbDialect::Sqlite => "id",
    };
    let null_ref = match d {
        DbDialect::Postgres => "$5::text IS NULL",
        DbDialect::Sqlite => "$5 IS NULL",
    };
    let null_alt = match d {
        DbDialect::Postgres => "$6::text IS NULL",
        DbDialect::Sqlite => "$6 IS NULL",
    };
    let null_vt = match d {
        DbDialect::Postgres => "$7::text IS NULL",
        DbDialect::Sqlite => "$7 IS NULL",
    };
    format!(
        "SELECT {id_cast} FROM beacon_variants
         WHERE dataset_id = $1
           AND {chrom}
           AND start <= $3
           AND \"end\" >= $4
           AND ({null_ref} OR reference = $5)
           AND ({null_alt} OR alternate = $6)
           AND ({null_vt} OR variant_type = $7)"
    )
}

/// JSON array string for SQLite `json_each` chromosome binding.
pub fn chromosomes_json(candidates: &[String]) -> String {
    serde_json::to_string(candidates).unwrap_or_else(|_| "[]".to_string())
}

#[cfg(test)]
mod tests {
    use super::{sql_pathogen_count, sql_pathogen_exists};
    use crate::pool::DbDialect;

    #[test]
    fn sqlite_pathogen_sql_does_not_use_postgres_text_cast_on_organism() {
        let count = sql_pathogen_count(DbDialect::Sqlite);
        let exists = sql_pathogen_exists(DbDialect::Sqlite);
        assert!(
            !count.contains("$1::text"),
            "sqlite count still has $1::text: {count}"
        );
        assert!(
            !exists.contains("$1::text"),
            "sqlite exists still has $1::text: {exists}"
        );
        assert!(count.contains("$1 IS NULL"));
        assert!(exists.contains("$1 IS NULL"));
    }
}
