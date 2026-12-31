// SPDX-License-Identifier: Apache-2.0
//! P2: an upload is a node in the provenance graph. Needs Postgres (recursive lineage):
//! set FERRUM_TEST_DATABASE_URL to an empty database; without it the test is skipped.

use ferrum_core::provenance::{IngestChannel, IngestRecord, ProvenanceNode};
use ferrum_provenance::ProvenanceStore;

#[tokio::test]
async fn upload_is_an_ingest_node_upstream_of_its_object() {
    let Ok(url) = std::env::var("FERRUM_TEST_DATABASE_URL") else {
        eprintln!("skipped: FERRUM_TEST_DATABASE_URL not set");
        return;
    };
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&url)
        .await
        .expect("connect");
    sqlx::raw_sql("DROP VIEW IF EXISTS provenance_lineage; DROP TABLE IF EXISTS provenance_edges; DROP TABLE IF EXISTS drs_objects;")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../../ferrum-core/migrations/20250101000008_provenance.up.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(
        "CREATE TABLE drs_objects (id TEXT PRIMARY KEY, name TEXT, size BIGINT NOT NULL DEFAULT 0, mime_type TEXT, created_time TIMESTAMPTZ);
         INSERT INTO drs_objects (id, name, size) VALUES ('obj-1', 'reads.fastq.gz', 42), ('obj-2', 'calls.vcf', 7);",
    )
    .execute(&pool)
    .await
    .unwrap();

    let store = ProvenanceStore::new(pool);
    let mut rec = IngestRecord::new(
        IngestChannel::UsbImport,
        Some("field-collector".into()),
        Some("lab-a".into()),
    );
    rec.origin = Some("field-node-1".into());
    rec.sample_origin = Some(serde_json::json!({"sample_id": "S1", "location": "Ilorin"}));
    store.record_ingest("obj-1", &rec).await.expect("record");
    store
        .record_derived_from("obj-1", "obj-2")
        .await
        .expect("derived");

    // Upstream of the derived object reaches the upload through obj-1.
    let g = store.upstream("obj-2", 5).await.expect("upstream");
    let ingest = g
        .nodes
        .iter()
        .find_map(|n| match n {
            ProvenanceNode::Ingest(r) => Some(r),
            _ => None,
        })
        .expect("ingest node in the lineage");
    assert_eq!(ingest.id, rec.id);
    assert_eq!(ingest.channel, IngestChannel::UsbImport);
    assert_eq!(ingest.by.as_deref(), Some("field-collector"));
    assert_eq!(ingest.origin.as_deref(), Some("field-node-1"));
    assert_eq!(ingest.sample_origin.as_ref().unwrap()["location"], "Ilorin");
    assert!(g
        .edges
        .iter()
        .any(|e| e.edge_type.as_str() == "ingested" && e.from_id == rec.id));
    // Many at once: every object gets its own node.
    let batch: Vec<_> = ["obj-2", "obj-3"]
        .map(|id| {
            let by = Some(format!("for-{id}"));
            let record = IngestRecord::new(IngestChannel::UrlRegister, by, None);
            (id.to_string(), record)
        })
        .to_vec();
    store.record_ingests(&batch).await.expect("many");
    store.record_ingests(&[]).await.expect("none");
    for (id, expected) in &batch {
        let up = store.upstream(id, 1).await.expect("upstream");
        let found = up
            .nodes
            .iter()
            .any(|n| matches!(n, ProvenanceNode::Ingest(r) if r.id == expected.id && r.by == expected.by));
        assert!(found, "ingest node of {id}");
    }

    let cy = g.to_cytoscape_json().to_string();
    assert!(cy.contains("\"type\":\"ingest\""), "{cy}");
    assert!(g.to_mermaid().contains("usb_import by field-collector"));

    // A reader who is neither admin nor the uploader sees how, not who.
    let mut shown = g.clone();
    shown.redact_people(Some("someone-else"), false);
    let r = shown
        .nodes
        .iter()
        .find_map(|n| match n {
            ProvenanceNode::Ingest(r) => Some(r),
            _ => None,
        })
        .unwrap();
    assert!(r.by.is_none() && r.team.is_none() && r.sample_origin.is_none());
    assert_eq!(r.channel, IngestChannel::UsbImport);
    assert_eq!(r.origin.as_deref(), Some("field-node-1"));
    let mut own = g.clone();
    own.redact_people(Some("field-collector"), false);
    assert!(own.to_mermaid().contains("by field-collector"));
}
