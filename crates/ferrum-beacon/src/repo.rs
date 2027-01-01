// SPDX-License-Identifier: Apache-2.0
use crate::error::Result;
use crate::handlers::PathogenFilterParams;
use ferrum_core::{
    chromosomes_json, sql_beacon_variant_count_coord, sql_beacon_variant_count_exact,
    sql_beacon_variant_exists_coord, sql_beacon_variant_exists_exact, sql_beacon_variant_match_ids,
    sql_pathogen_count, sql_pathogen_exists, DbDialect, FerrumPool, OrganismFilter,
};

pub struct BeaconRepo {
    pool: FerrumPool,
    #[allow(dead_code)]
    dialect: DbDialect,
}

impl BeaconRepo {
    pub fn new(pool: FerrumPool) -> Self {
        let dialect = pool.dialect();
        Self { pool, dialect }
    }

    fn chromosome_candidates(chromosome: &str) -> Vec<String> {
        let mut out = vec![chromosome.to_string()];
        if let Some(tail) = chromosome.strip_prefix("chr") {
            if !tail.is_empty() {
                out.push(tail.to_string());
            }
        } else {
            out.push(format!("chr{chromosome}"));
        }
        out.sort();
        out.dedup();
        out
    }

    pub async fn variant_exists(
        &self,
        dataset_id: &str,
        chromosome: &str,
        start: i64,
        end: i64,
        reference: Option<&str>,
        alternate: Option<&str>,
    ) -> Result<bool> {
        let candidates = Self::chromosome_candidates(chromosome);

        if let (Some(reference), Some(alternate)) = (reference, alternate) {
            let row: (bool,) = match &self.pool {
                FerrumPool::Postgres(p) => {
                    sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_exists_exact(
                        DbDialect::Postgres,
                    )))
                    .bind(dataset_id)
                    .bind(&candidates)
                    .bind(end)
                    .bind(start)
                    .bind(reference)
                    .bind(alternate)
                    .fetch_one(p)
                    .await?
                }
                FerrumPool::Sqlite(p) => {
                    sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_exists_exact(
                        DbDialect::Sqlite,
                    )))
                    .bind(dataset_id)
                    .bind(chromosomes_json(&candidates))
                    .bind(end)
                    .bind(start)
                    .bind(reference)
                    .bind(alternate)
                    .fetch_one(p)
                    .await?
                }
            };

            if row.0 {
                return Ok(true);
            }
        }

        let row: (bool,) = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_exists_coord(
                    DbDialect::Postgres,
                )))
                .bind(dataset_id)
                .bind(&candidates)
                .bind(end)
                .bind(start)
                .fetch_one(p)
                .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_exists_coord(
                    DbDialect::Sqlite,
                )))
                .bind(dataset_id)
                .bind(chromosomes_json(&candidates))
                .bind(end)
                .bind(start)
                .fetch_one(p)
                .await?
            }
        };
        Ok(row.0)
    }

    pub async fn variant_count(
        &self,
        dataset_id: &str,
        chromosome: &str,
        start: i64,
        end: i64,
        reference: Option<&str>,
        alternate: Option<&str>,
    ) -> Result<i64> {
        let candidates = Self::chromosome_candidates(chromosome);

        if let (Some(reference), Some(alternate)) = (reference, alternate) {
            let row: (i64,) = match &self.pool {
                FerrumPool::Postgres(p) => {
                    sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_count_exact(
                        DbDialect::Postgres,
                    )))
                    .bind(dataset_id)
                    .bind(&candidates)
                    .bind(end)
                    .bind(start)
                    .bind(reference)
                    .bind(alternate)
                    .fetch_one(p)
                    .await?
                }
                FerrumPool::Sqlite(p) => {
                    sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_count_exact(
                        DbDialect::Sqlite,
                    )))
                    .bind(dataset_id)
                    .bind(chromosomes_json(&candidates))
                    .bind(end)
                    .bind(start)
                    .bind(reference)
                    .bind(alternate)
                    .fetch_one(p)
                    .await?
                }
            };

            if row.0 > 0 {
                return Ok(row.0);
            }
        }

        let row: (i64,) = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_count_coord(
                    DbDialect::Postgres,
                )))
                .bind(dataset_id)
                .bind(&candidates)
                .bind(end)
                .bind(start)
                .fetch_one(p)
                .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_count_coord(
                    DbDialect::Sqlite,
                )))
                .bind(dataset_id)
                .bind(chromosomes_json(&candidates))
                .bind(end)
                .bind(start)
                .fetch_one(p)
                .await?
            }
        };
        Ok(row.0)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn variant_match_ids(
        &self,
        dataset_id: &str,
        chromosome: &str,
        start: i64,
        end: i64,
        reference: Option<&str>,
        alternate: Option<&str>,
        variant_type: Option<&str>,
    ) -> Result<Vec<i64>> {
        let candidates = Self::chromosome_candidates(chromosome);

        let rows: Vec<(i64,)> = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_match_ids(
                    DbDialect::Postgres,
                )))
                .bind(dataset_id)
                .bind(&candidates)
                .bind(end)
                .bind(start)
                .bind(reference)
                .bind(alternate)
                .bind(variant_type)
                .fetch_all(p)
                .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as(sqlx::AssertSqlSafe(sql_beacon_variant_match_ids(
                    DbDialect::Sqlite,
                )))
                .bind(dataset_id)
                .bind(chromosomes_json(&candidates))
                .bind(end)
                .bind(start)
                .bind(reference)
                .bind(alternate)
                .bind(variant_type)
                .fetch_all(p)
                .await?
            }
        };

        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    pub async fn dataset_id_for_assembly(&self, assembly_id: &str) -> Result<Option<String>> {
        let row: Option<(String,)> = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as("SELECT id FROM beacon_datasets WHERE assembly_id = $1 LIMIT 1")
                    .bind(assembly_id)
                    .fetch_optional(p)
                    .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as("SELECT id FROM beacon_datasets WHERE assembly_id = $1 LIMIT 1")
                    .bind(assembly_id)
                    .fetch_optional(p)
                    .await?
            }
        };
        Ok(row.map(|r| r.0))
    }

    /// Every dataset with its access level (F11).
    pub async fn list_dataset_access(&self) -> Result<Vec<DatasetAccess>> {
        let sql = "SELECT id, name, assembly_id, access_level FROM beacon_datasets ORDER BY id";
        let rows: Vec<(String, Option<String>, Option<String>, String)> = match &self.pool {
            FerrumPool::Postgres(p) => sqlx::query_as(sql).fetch_all(p).await?,
            FerrumPool::Sqlite(p) => sqlx::query_as(sql).fetch_all(p).await?,
        };
        Ok(rows
            .into_iter()
            .map(|(id, name, assembly_id, level)| DatasetAccess {
                id,
                name,
                assembly_id,
                access_level: AccessLevel::parse(&level).unwrap_or(AccessLevel::Controlled),
            })
            .collect())
    }

    /// Set a dataset's access level. `false` when the dataset does not exist.
    pub async fn set_dataset_access(&self, id: &str, level: AccessLevel) -> Result<bool> {
        let sql = "UPDATE beacon_datasets SET access_level = $1 WHERE id = $2";
        let done = match &self.pool {
            FerrumPool::Postgres(p) => sqlx::query(sql)
                .bind(level.as_str())
                .bind(id)
                .execute(p)
                .await?
                .rows_affected(),
            FerrumPool::Sqlite(p) => sqlx::query(sql)
                .bind(level.as_str())
                .bind(id)
                .execute(p)
                .await?
                .rows_affected(),
        };
        Ok(done > 0)
    }

    pub async fn list_datasets(&self) -> Result<Vec<(String, Option<String>, Option<String>)>> {
        let rows = match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query_as::<_, (String, Option<String>, Option<String>)>(
                    "SELECT id, name, assembly_id FROM beacon_datasets ORDER BY id",
                )
                .fetch_all(p)
                .await?
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query_as::<_, (String, Option<String>, Option<String>)>(
                    "SELECT id, name, assembly_id FROM beacon_datasets ORDER BY id",
                )
                .fetch_all(p)
                .await?
            }
        };
        Ok(rows)
    }

    /// Pathogen annotation existence (multi-organism Beacon).
    pub async fn pathogen_exists(
        &self,
        p: &PathogenFilterParams,
        visible_datasets: &[String],
    ) -> Result<bool> {
        let Some(b) = PathogenBinds::new(p, visible_datasets) else {
            return Ok(false);
        };
        let row: (bool,) = match &self.pool {
            FerrumPool::Postgres(pool) => {
                b.bind(sqlx::query_as(sqlx::AssertSqlSafe(sql_pathogen_exists(
                    DbDialect::Postgres,
                ))))
                .fetch_one(pool)
                .await?
            }
            FerrumPool::Sqlite(pool) => {
                b.bind(sqlx::query_as(sqlx::AssertSqlSafe(sql_pathogen_exists(
                    DbDialect::Sqlite,
                ))))
                .fetch_one(pool)
                .await?
            }
        };
        Ok(row.0)
    }

    /// Organism name stored with an NCBI Taxonomy id (newest annotation wins).
    pub async fn organism_for_taxon(&self, taxon_id: i64) -> Result<Option<String>> {
        let sql = "SELECT organism FROM pathogen_annotations WHERE taxon_id = $1 ORDER BY created_at DESC LIMIT 1";
        let row: Option<(String,)> = match &self.pool {
            FerrumPool::Postgres(p) => sqlx::query_as(sql).bind(taxon_id).fetch_optional(p).await?,
            FerrumPool::Sqlite(p) => sqlx::query_as(sql).bind(taxon_id).fetch_optional(p).await?,
        };
        Ok(row.map(|r| r.0))
    }

    /// Distinct NCBI Taxonomy ids with an organism name, for `/filtering_terms`.
    pub async fn pathogen_taxa(&self) -> Result<Vec<(i64, String)>> {
        let sql = "SELECT taxon_id, MIN(organism) FROM pathogen_annotations WHERE taxon_id IS NOT NULL GROUP BY taxon_id ORDER BY taxon_id LIMIT 1000";
        let rows: Vec<(i64, String)> = match &self.pool {
            FerrumPool::Postgres(p) => sqlx::query_as(sql).fetch_all(p).await?,
            FerrumPool::Sqlite(p) => sqlx::query_as(sql).fetch_all(p).await?,
        };
        Ok(rows)
    }

    /// Pathogen annotation count.
    pub async fn pathogen_count(
        &self,
        p: &PathogenFilterParams,
        visible_datasets: &[String],
    ) -> Result<i64> {
        let Some(b) = PathogenBinds::new(p, visible_datasets) else {
            return Ok(0);
        };
        let row: (i64,) = match &self.pool {
            FerrumPool::Postgres(pool) => {
                b.bind(sqlx::query_as(sqlx::AssertSqlSafe(sql_pathogen_count(
                    DbDialect::Postgres,
                ))))
                .fetch_one(pool)
                .await?
            }
            FerrumPool::Sqlite(pool) => {
                b.bind(sqlx::query_as(sqlx::AssertSqlSafe(sql_pathogen_count(
                    DbDialect::Sqlite,
                ))))
                .fetch_one(pool)
                .await?
            }
        };
        Ok(row.0)
    }

    /// Ensure a Beacon dataset row exists (idempotent).
    /// Creates the dataset with `level_if_new`, or updates its name. The level of a dataset
    /// that exists stays what an administrator made it.
    pub async fn ensure_dataset(
        &self,
        id: &str,
        name: &str,
        description: Option<&str>,
        assembly_id: &str,
        level_if_new: AccessLevel,
    ) -> Result<()> {
        match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query(
                    "INSERT INTO beacon_datasets (id, name, description, assembly_id, access_level)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (id) DO UPDATE SET
                       name = EXCLUDED.name,
                       description = COALESCE(EXCLUDED.description, beacon_datasets.description)",
                )
                .bind(id)
                .bind(name)
                .bind(description)
                .bind(assembly_id)
                .bind(level_if_new.as_str())
                .execute(p)
                .await?;
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query(
                    "INSERT INTO beacon_datasets (id, name, description, assembly_id, access_level)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (id) DO UPDATE SET
                       name = excluded.name,
                       description = COALESCE(excluded.description, beacon_datasets.description)",
                )
                .bind(id)
                .bind(name)
                .bind(description)
                .bind(assembly_id)
                .bind(level_if_new.as_str())
                .execute(p)
                .await?;
            }
        }
        Ok(())
    }

    /// Insert pathogen annotation (tests and ingest helpers).
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_pathogen_annotation(
        &self,
        id: &str,
        organism: &str,
        amr_genes: &[String],
        serotype: Option<&str>,
        ont_qscore_min: Option<f32>,
        drs_object_id: Option<&str>,
        dataset_id: Option<&str>,
    ) -> Result<()> {
        let organism = ferrum_core::normalize_organism(organism);
        let organism = organism.as_str();
        let amr_json = serde_json::to_value(amr_genes).unwrap_or(serde_json::json!([]));
        match &self.pool {
            FerrumPool::Postgres(p) => {
                sqlx::query(
                    "INSERT INTO pathogen_annotations (id, dataset_id, drs_object_id, organism, amr_genes, serotype, virulence_factors, ont_qscore_min)
                     VALUES ($1, $2, $3, $4, $5, $6, '[]', $7)",
                )
                .bind(id)
                .bind(dataset_id)
                .bind(drs_object_id)
                .bind(organism)
                .bind(amr_json)
                .bind(serotype)
                .bind(ont_qscore_min)
                .execute(p)
                .await?;
            }
            FerrumPool::Sqlite(p) => {
                sqlx::query(
                    "INSERT INTO pathogen_annotations (id, dataset_id, drs_object_id, organism, amr_genes, serotype, virulence_factors, ont_qscore_min)
                     VALUES ($1, $2, $3, $4, $5, $6, '[]', $7)",
                )
                .bind(id)
                .bind(dataset_id)
                .bind(drs_object_id)
                .bind(organism)
                .bind(amr_json)
                .bind(serotype)
                .bind(ont_qscore_min)
                .execute(p)
                .await?;
            }
        }
        Ok(())
    }
}

/// SQL parameters `$1`..`$12` of the pathogen queries (see `ferrum_core::sql_pathogen_count`).
struct PathogenBinds {
    organism: Option<String>,
    amr_gene: Option<String>,
    serotype: Option<String>,
    min_qscore: Option<f32>,
    taxon_id: Option<i64>,
    visible: String,
    date_from: Option<String>,
    date_to: Option<String>,
    country: Option<String>,
    host: Option<String>,
    host_taxon_id: Option<i64>,
    sample_type: Option<String>,
}

impl PathogenBinds {
    /// `None` when a name filter normalizes to nothing: such a filter matches no annotation.
    fn new(p: &PathogenFilterParams, visible_datasets: &[String]) -> Option<Self> {
        let organism = match p.organism.as_deref().map(OrganismFilter::parse) {
            Some(None) => return None,
            other => other.flatten(),
        };
        let host = match p.host.as_deref().map(OrganismFilter::parse) {
            Some(None) => return None,
            other => other.flatten(),
        };
        let (organism, taxon_id) = OrganismFilter::binds(organism.as_ref());
        let (host, host_taxon_id) = OrganismFilter::binds(host.as_ref());
        Some(Self {
            organism,
            amr_gene: p.amr_gene.clone(),
            serotype: p.serotype.clone(),
            min_qscore: p.min_qscore,
            taxon_id,
            visible: visible_json(visible_datasets),
            date_from: p.collection_date_from.clone(),
            date_to: p.collection_date_to.clone(),
            country: p.country.clone(),
            host,
            host_taxon_id,
            sample_type: p.sample_type.clone(),
        })
    }

    fn bind<'q, DB, O>(
        self,
        q: sqlx::query::QueryAs<'q, DB, O, <DB as sqlx::Database>::Arguments>,
    ) -> sqlx::query::QueryAs<'q, DB, O, <DB as sqlx::Database>::Arguments>
    where
        DB: sqlx::Database,
        Option<String>: sqlx::Encode<'q, DB> + sqlx::Type<DB>,
        Option<f32>: sqlx::Encode<'q, DB> + sqlx::Type<DB>,
        Option<i64>: sqlx::Encode<'q, DB> + sqlx::Type<DB>,
        String: sqlx::Encode<'q, DB> + sqlx::Type<DB>,
    {
        q.bind(self.organism)
            .bind(self.amr_gene)
            .bind(self.serotype)
            .bind(self.min_qscore)
            .bind(self.taxon_id)
            .bind(self.visible)
            .bind(self.date_from)
            .bind(self.date_to)
            .bind(self.country)
            .bind(self.host)
            .bind(self.host_taxon_id)
            .bind(self.sample_type)
    }
}

fn visible_json(ids: &[String]) -> String {
    serde_json::to_string(ids).unwrap_or_else(|_| "[]".into())
}

/// Who may see a Beacon dataset's records (F11). Unknown stored values read as `controlled`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum AccessLevel {
    /// Anyone, without signing in.
    Public,
    /// Any signed-in user.
    Registered,
    /// A ControlledAccessGrants visa for the dataset id, a Ferrum admin, or an emergency
    /// recipient under an active Outbreak Mode policy for the queried organism.
    Controlled,
}

impl AccessLevel {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "public" => Some(Self::Public),
            "registered" => Some(Self::Registered),
            "controlled" => Some(Self::Controlled),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Registered => "registered",
            Self::Controlled => "controlled",
        }
    }

    /// Beacon v2 `securityLevels` value.
    pub fn beacon_security_level(self) -> &'static str {
        match self {
            Self::Public => "PUBLIC",
            Self::Registered => "REGISTERED",
            Self::Controlled => "CONTROLLED",
        }
    }
}

/// A Beacon dataset and its access level.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct DatasetAccess {
    pub id: String,
    pub name: Option<String>,
    pub assembly_id: Option<String>,
    pub access_level: AccessLevel,
}

/// What a requester may see (F11).
#[derive(Debug, Clone, Default)]
pub struct BeaconViewer {
    /// Signed in (not the placeholder identity of an auth-off node).
    pub registered: bool,
    /// Ferrum admin: every dataset.
    pub admin: bool,
    /// Emergency recipient under an active Outbreak Mode policy for the queried organism.
    pub emergency: bool,
    /// Dataset ids from ControlledAccessGrants visas.
    pub grants: Vec<String>,
}

impl BeaconViewer {
    pub fn may_see(&self, dataset: &DatasetAccess) -> bool {
        match dataset.access_level {
            AccessLevel::Public => true,
            AccessLevel::Registered => self.registered || self.admin || self.emergency,
            AccessLevel::Controlled => {
                self.admin || self.emergency || self.grants.iter().any(|g| g == &dataset.id)
            }
        }
    }
}
