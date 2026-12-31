// SPDX-License-Identifier: Apache-2.0
//! Provenance graph store (Postgres): DRS objects and WES runs, the edges between them.
//! Moved out of `ferrum-core` (ADR-043 phase 3); implements [`ferrum_core::Provenance`].
//! The graph types stay in core. Tables are still created by the core migrations.

use ferrum_core::provenance::{
    EdgeType, IngestRecord, NodeType, ProvenanceEdge, ProvenanceGraph, ProvenanceNode,
};
use ferrum_core::Result;
use sqlx::PgPool;
use time::OffsetDateTime;

/// Provenance store (PostgreSQL only; uses recursive lineage).
pub struct ProvenanceStore {
    pool: PgPool,
}

impl ProvenanceStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    fn insert_edge(
        &self,
        from_type: NodeType,
        from_id: &str,
        to_type: NodeType,
        to_id: &str,
        edge_type: EdgeType,
        metadata: Option<serde_json::Value>,
    ) -> impl std::future::Future<Output = Result<()>> + Send {
        let pool = self.pool.clone();
        let id = ulid::Ulid::new().to_string();
        let from_id = from_id.to_string();
        let to_id = to_id.to_string();
        let from_type_str = from_type.as_str().to_string();
        let to_type_str = to_type.as_str().to_string();
        let edge_type_str = edge_type.as_str().to_string();
        let meta = metadata.unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
        async move {
            sqlx::query(
                r#"INSERT INTO provenance_edges (id, from_type, from_id, to_type, to_id, edge_type, metadata)
                   VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
            )
            .bind(&id)
            .bind(&from_type_str)
            .bind(&from_id)
            .bind(&to_type_str)
            .bind(&to_id)
            .bind(&edge_type_str)
            .bind(&meta)
            .execute(&pool)
            .await?;
            Ok(())
        }
    }

    /// Record that a WES run consumed a DRS object as input.
    pub async fn record_wes_input(&self, run_id: &str, object_id: &str) -> Result<()> {
        self.insert_edge(
            NodeType::DrsObject,
            object_id,
            NodeType::WesRun,
            run_id,
            EdgeType::Input,
            None,
        )
        .await
    }

    /// Record that a WES run produced a DRS object as output.
    pub async fn record_wes_output(&self, run_id: &str, object_id: &str) -> Result<()> {
        self.insert_edge(
            NodeType::WesRun,
            run_id,
            NodeType::DrsObject,
            object_id,
            EdgeType::Output,
            None,
        )
        .await
    }

    /// Record that an object was derived from another (e.g. ingest with derived_from).
    pub async fn record_derived_from(
        &self,
        from_object_id: &str,
        to_object_id: &str,
    ) -> Result<()> {
        self.insert_edge(
            NodeType::DrsObject,
            from_object_id,
            NodeType::DrsObject,
            to_object_id,
            EdgeType::DerivedFrom,
            None,
        )
        .await
    }

    /// Record one upload (P2): an `ingest` node, kept as the edge's metadata, with an
    /// `ingested` edge to the object.
    pub async fn record_ingest(&self, object_id: &str, record: &IngestRecord) -> Result<()> {
        let meta = serde_json::to_value(record)
            .map_err(|e| ferrum_core::FerrumError::ValidationError(e.to_string()))?;
        self.insert_edge(
            NodeType::Ingest,
            &record.id,
            NodeType::DrsObject,
            object_id,
            EdgeType::Ingested,
            Some(meta),
        )
        .await
    }

    /// [`Self::record_ingest`] for many objects, in one statement.
    pub async fn record_ingests(&self, records: &[(String, IngestRecord)]) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        let metadata = records
            .iter()
            .map(|(_, r)| serde_json::to_value(r))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| ferrum_core::FerrumError::ValidationError(e.to_string()))?;
        let ids: Vec<String> = records
            .iter()
            .map(|_| ulid::Ulid::new().to_string())
            .collect();
        let from: Vec<&str> = records.iter().map(|(_, r)| r.id.as_str()).collect();
        let to: Vec<&str> = records.iter().map(|(id, _)| id.as_str()).collect();
        sqlx::query(
            r#"INSERT INTO provenance_edges (id, from_type, from_id, to_type, to_id, edge_type, metadata)
               SELECT id, $5, from_id, $6, to_id, $7, metadata
               FROM UNNEST($1::text[], $2::text[], $3::text[], $4::jsonb[]) AS r (id, from_id, to_id, metadata)"#,
        )
        .bind(&ids)
        .bind(&from)
        .bind(&to)
        .bind(&metadata)
        .bind(NodeType::Ingest.as_str())
        .bind(NodeType::DrsObject.as_str())
        .bind(EdgeType::Ingested.as_str())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Fetch edges and build graph with node details from DB (drs_objects, wes_runs).
    async fn edges_to_graph(
        pool: &PgPool,
        edges: Vec<(String, String, String, String, String)>,
    ) -> Result<ProvenanceGraph> {
        use std::collections::HashSet;

        type DrsObjectRow = (
            String,
            Option<String>,
            i64,
            Option<String>,
            Option<OffsetDateTime>,
        );
        type WesRunRow = (
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<OffsetDateTime>,
        );

        let mut node_ids = HashSet::new();
        for (ft, fid, tt, tid, _) in &edges {
            node_ids.insert((ft.as_str(), fid.as_str()));
            node_ids.insert((tt.as_str(), tid.as_str()));
        }
        let mut nodes = Vec::new();
        let mut drs_ids = Vec::new();
        let mut wes_ids = Vec::new();
        let mut ingest_ids = Vec::new();
        for (ty, id) in &node_ids {
            match *ty {
                "drs_object" => drs_ids.push((*id).to_string()),
                "ingest" => ingest_ids.push((*id).to_string()),
                _ => wes_ids.push((*id).to_string()),
            }
        }

        // An ingest node lives in its edge's metadata (P2).
        let mut ingest_by_id = std::collections::HashMap::new();
        if !ingest_ids.is_empty() {
            let rows: Vec<(String, serde_json::Value)> = sqlx::query_as(
                "SELECT from_id, metadata FROM provenance_edges WHERE from_type = 'ingest' AND from_id = ANY($1)",
            )
            .bind(&ingest_ids)
            .fetch_all(pool)
            .await?;
            for (id, meta) in rows {
                if let Ok(rec) = serde_json::from_value::<IngestRecord>(meta) {
                    ingest_by_id.insert(id, rec);
                }
            }
        }

        let mut drs_by_id = std::collections::HashMap::new();
        if !drs_ids.is_empty() {
            let rows: Vec<DrsObjectRow> = sqlx::query_as(
                "SELECT id, name, size, mime_type, created_time FROM drs_objects WHERE id = ANY($1)",
            )
            .bind(&drs_ids)
            .fetch_all(pool)
            .await?;
            for (id, name, size, mime_type, created_at) in rows {
                drs_by_id.insert(id, (name, size, mime_type, created_at));
            }
        }

        let mut wes_by_id = std::collections::HashMap::new();
        if !wes_ids.is_empty() {
            let rows: Vec<WesRunRow> = sqlx::query_as(
                "SELECT run_id, workflow_type, workflow_url, state, created_at FROM wes_runs WHERE run_id = ANY($1)",
            )
            .bind(&wes_ids)
            .fetch_all(pool)
            .await?;
            for (id, workflow_type, workflow_url, state, created_at) in rows {
                wes_by_id.insert(id, (workflow_type, workflow_url, state, created_at));
            }
        }

        for (ty, id) in &node_ids {
            if *ty == "ingest" {
                if let Some(rec) = ingest_by_id.remove(*id) {
                    nodes.push(ProvenanceNode::Ingest(rec));
                }
                continue;
            }
            if *ty == "drs_object" {
                if let Some((name, size, mime_type, created_at)) = drs_by_id.remove(*id) {
                    nodes.push(ProvenanceNode::DrsObject {
                        id: (*id).to_string(),
                        name,
                        size,
                        mime_type,
                        created_at,
                    });
                } else {
                    nodes.push(ProvenanceNode::DrsObject {
                        id: (*id).to_string(),
                        name: None,
                        size: 0,
                        mime_type: None,
                        created_at: None,
                    });
                }
            } else if let Some((workflow_type, workflow_url, state, created_at)) =
                wes_by_id.remove(*id)
            {
                nodes.push(ProvenanceNode::WesRun {
                    id: (*id).to_string(),
                    workflow_type,
                    workflow_url,
                    state,
                    created_at,
                });
            } else {
                nodes.push(ProvenanceNode::WesRun {
                    id: (*id).to_string(),
                    workflow_type: None,
                    workflow_url: None,
                    state: None,
                    created_at: None,
                });
            }
        }
        let edge_list: Vec<ProvenanceEdge> = edges
            .into_iter()
            .map(
                |(from_type, from_id, to_type, to_id, edge_type)| ProvenanceEdge {
                    id: ulid::Ulid::new().to_string(),
                    from_type: from_type.parse().unwrap_or(NodeType::DrsObject),
                    from_id,
                    to_type: to_type.parse().unwrap_or(NodeType::DrsObject),
                    to_id,
                    edge_type: edge_type.parse().unwrap_or(EdgeType::Input),
                    created_at: None,
                    metadata: serde_json::Value::Object(serde_json::Map::new()),
                },
            )
            .collect();
        Ok(ProvenanceGraph {
            nodes,
            edges: edge_list,
        })
    }

    /// Upstream lineage of a DRS object (what produced it, recursively).
    pub async fn upstream(&self, object_id: &str, max_depth: u32) -> Result<ProvenanceGraph> {
        let depth = max_depth.clamp(1, 20);
        let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
            r#"SELECT from_type, from_id, to_type, to_id, edge_type
               FROM provenance_lineage
               WHERE to_type = 'drs_object' AND to_id = $1 AND depth <= $2
               ORDER BY depth"#,
        )
        .bind(object_id)
        .bind(depth as i32)
        .fetch_all(&self.pool)
        .await?;
        Self::edges_to_graph(&self.pool, rows).await
    }

    /// Downstream lineage (what was derived from this object).
    pub async fn downstream(&self, object_id: &str, max_depth: u32) -> Result<ProvenanceGraph> {
        let depth = max_depth.clamp(1, 20);
        let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
            r#"SELECT from_type, from_id, to_type, to_id, edge_type
               FROM provenance_lineage
               WHERE from_type = 'drs_object' AND from_id = $1 AND depth <= $2
               ORDER BY depth"#,
        )
        .bind(object_id)
        .bind(depth as i32)
        .fetch_all(&self.pool)
        .await?;
        Self::edges_to_graph(&self.pool, rows).await
    }

    /// Both directions for an object.
    pub async fn both(&self, object_id: &str, max_depth: u32) -> Result<ProvenanceGraph> {
        let mut up = self.upstream(object_id, max_depth).await?;
        let down = self.downstream(object_id, max_depth).await?;
        up.nodes.extend(down.nodes);
        up.edges.extend(down.edges);
        Ok(up)
    }

    /// Complete lineage subgraph for a WES run: inputs, outputs, and their lineage.
    pub async fn run_lineage(&self, run_id: &str) -> Result<ProvenanceGraph> {
        let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
            r#"SELECT from_type, from_id, to_type, to_id, edge_type
               FROM provenance_edges
               WHERE (from_id = $1 AND from_type = 'wes_run')
                  OR (to_id = $1 AND to_type = 'wes_run')"#,
        )
        .bind(run_id)
        .fetch_all(&self.pool)
        .await?;
        Self::edges_to_graph(&self.pool, rows).await
    }

    /// Generic subgraph: root_id + root_type (drs_object | wes_run), direction, depth.
    pub async fn subgraph(
        &self,
        root_id: &str,
        root_type: &str,
        direction: &str,
        max_depth: u32,
    ) -> Result<ProvenanceGraph> {
        let depth = max_depth.clamp(1, 20);
        let rows = if root_type == "wes_run" {
            self.run_lineage(root_id).await?
        } else {
            match direction {
                "upstream" => self.upstream(root_id, depth).await?,
                "downstream" => self.downstream(root_id, depth).await?,
                _ => self.both(root_id, depth).await?,
            }
        };
        Ok(rows)
    }
}

#[async_trait::async_trait]
impl ferrum_core::Provenance for ProvenanceStore {
    async fn record_wes_input(&self, run_id: &str, object_id: &str) -> Result<()> {
        ProvenanceStore::record_wes_input(self, run_id, object_id).await
    }
    async fn record_wes_output(&self, run_id: &str, object_id: &str) -> Result<()> {
        ProvenanceStore::record_wes_output(self, run_id, object_id).await
    }
    async fn record_derived_from(&self, from_object_id: &str, to_object_id: &str) -> Result<()> {
        ProvenanceStore::record_derived_from(self, from_object_id, to_object_id).await
    }

    async fn record_ingest(&self, object_id: &str, record: &IngestRecord) -> Result<()> {
        ProvenanceStore::record_ingest(self, object_id, record).await
    }
    async fn record_ingests(&self, records: &[(String, IngestRecord)]) -> Result<()> {
        ProvenanceStore::record_ingests(self, records).await
    }
    async fn upstream(&self, object_id: &str, max_depth: u32) -> Result<ProvenanceGraph> {
        ProvenanceStore::upstream(self, object_id, max_depth).await
    }
    async fn downstream(&self, object_id: &str, max_depth: u32) -> Result<ProvenanceGraph> {
        ProvenanceStore::downstream(self, object_id, max_depth).await
    }
    async fn both(&self, object_id: &str, max_depth: u32) -> Result<ProvenanceGraph> {
        ProvenanceStore::both(self, object_id, max_depth).await
    }
    async fn run_lineage(&self, run_id: &str) -> Result<ProvenanceGraph> {
        ProvenanceStore::run_lineage(self, run_id).await
    }
    async fn subgraph(
        &self,
        root_id: &str,
        root_type: &str,
        direction: &str,
        max_depth: u32,
    ) -> Result<ProvenanceGraph> {
        ProvenanceStore::subgraph(self, root_id, root_type, direction, max_depth).await
    }
}

/// This crate's migrations after the v0.5.3 baseline (ADR-043 point 3); the gateway
/// runs them when this crate is built in.
pub fn migrations() -> ferrum_core::migrate::CrateMigrations {
    ferrum_core::crate_migrations!("ferrum-provenance")
}
