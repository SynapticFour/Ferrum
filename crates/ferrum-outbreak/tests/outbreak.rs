// SPDX-License-Identifier: Apache-2.0
use ferrum_core::{OutbreakConfig, OutbreakPolicy};
use ferrum_outbreak::{
    build_gisaid_package, ActivateRequest, DeactivateRequest, GisaidEntry, OutbreakService,
    PathogenPackageRow,
};

async fn sqlite_service(policies: Vec<OutbreakPolicy>) -> OutbreakService {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .expect("migrate");
    ferrum_core::migrate::run_shared_migrations(&ferrum_core::FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    OutbreakService::new(
        ferrum_core::FerrumPool::Sqlite(pool),
        OutbreakConfig {
            enabled: true,
            policies,
        },
    )
}

fn mpox_policy() -> OutbreakPolicy {
    OutbreakPolicy {
        name: "mpox_who_emergency".into(),
        trigger_pathogen: "Monkeypox_virus".into(),
        emergency_recipients: vec!["who.int".into(), "africacdc.org".into()],
        access_level: "beacon_only".into(),
        gisaid_auto_package: true,
    }
}

#[tokio::test]
async fn test_outbreak_activate_deactivate() {
    let svc = sqlite_service(vec![mpox_policy()]).await;
    svc.activate(&ActivateRequest {
        policy: "mpox_who_emergency".into(),
        activated_by: "ops@lab.org".into(),
    })
    .await
    .expect("activate");

    assert!(svc
        .emergency_beacon_access("who.int", "Monkeypox_virus")
        .await
        .expect("access"));

    svc.deactivate(
        &DeactivateRequest {
            policy: "mpox_who_emergency".into(),
            reason: "contained".into(),
        },
        "ops@lab.org",
    )
    .await
    .expect("deactivate");

    assert!(!svc
        .emergency_beacon_access("who.int", "Monkeypox_virus")
        .await
        .expect("access"));
}

#[tokio::test]
async fn test_outbreak_audit_immutable() {
    let svc = sqlite_service(vec![mpox_policy()]).await;
    svc.activate(&ActivateRequest {
        policy: "mpox_who_emergency".into(),
        activated_by: "ops@lab.org".into(),
    })
    .await
    .expect("activate");
    svc.audit_beacon_query(
        "mpox_who_emergency",
        "who-user",
        "who.int",
        "Monkeypox_virus",
        "organism filter",
    )
    .await
    .expect("audit");

    let count = svc.audit_count().await.expect("count");
    assert!(count >= 2);
}

#[tokio::test]
async fn test_outbreak_audit_immutable_no_delete() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .expect("migrate");
    ferrum_core::migrate::run_shared_migrations(&ferrum_core::FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    sqlx::query(
        "INSERT INTO outbreak_audit (policy_name, action, actor) VALUES ('p', 'activate', 'a')",
    )
    .execute(&pool)
    .await
    .expect("insert");
    let err = sqlx::query("DELETE FROM outbreak_audit")
        .execute(&pool)
        .await
        .expect_err("delete blocked by trigger");
    assert!(err.to_string().contains("append-only") || err.to_string().contains("ABORT"));
}

#[test]
fn test_gisaid_package_generation() {
    let entries = vec![
        GisaidEntry {
            virus_name: "hCoV-19/Test/001/2024".into(),
            organism: "Monkeypox_virus".into(),
            collection_date: "2024-01-15".into(),
            location: "Africa/NG".into(),
            host: "Human".into(),
            submitting_lab: "Test Lab".into(),
            submitting_lab_address: "Test City".into(),
            originating_lab: "Test Reference Lab".into(),
            sequence: "ATCGATCG".into(),
            sequencing_technology: Some("Oxford Nanopore MinION".into()),
            ..Default::default()
        },
        GisaidEntry {
            virus_name: "hCoV-19/Test/002/2024".into(),
            organism: "Monkeypox_virus".into(),
            collection_date: "2024-02-01".into(),
            location: "Africa/KE".into(),
            host: "Human".into(),
            submitting_lab: "Test Lab".into(),
            submitting_lab_address: "Test City".into(),
            originating_lab: "Test Reference Lab".into(),
            sequence: "GGCCTTAA".into(),
            ..Default::default()
        },
        GisaidEntry {
            virus_name: "hCoV-19/Test/003/2024".into(),
            organism: "Monkeypox_virus".into(),
            collection_date: "2024-02-10".into(),
            location: "Africa/ZA".into(),
            host: "Human".into(),
            submitting_lab: "Test Lab".into(),
            submitting_lab_address: "Test City".into(),
            originating_lab: "Test Reference Lab".into(),
            sequence: "NNNNNNNN".into(),
            ..Default::default()
        },
    ];
    let archive = build_gisaid_package("mpox_who_emergency", &entries).expect("package");
    assert!(!archive.is_empty());
    let decoded = flate2::read::GzDecoder::new(&archive[..]);
    let mut archive = tar::Archive::new(decoded);
    let mut found_fasta = false;
    for entry in archive.entries().expect("entries") {
        let mut entry = entry.expect("entry");
        if entry.path().expect("path").to_string_lossy() == "sequences.fasta" {
            found_fasta = true;
            let mut buf = String::new();
            use std::io::Read;
            entry.read_to_string(&mut buf).expect("read");
            assert!(buf.contains("hCoV-19/Test/001/2024"));
        }
    }
    assert!(found_fasta);
}

/// F12: the read API returns activations, approvals and the audit trail.
#[tokio::test]
async fn test_outbreak_read_api() {
    let svc = sqlite_service(vec![mpox_policy()]).await;
    svc.activate(&ActivateRequest {
        policy: "mpox_who_emergency".into(),
        activated_by: "ops@lab.org".into(),
    })
    .await
    .expect("activate");
    svc.audit_beacon_query(
        "mpox_who_emergency",
        "who-user",
        "https://login.who.int",
        "Monkeypox virus",
        "organism filter",
    )
    .await
    .expect("audit");

    let active = svc.list_activations(true, 10).await.expect("activations");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].policy_name, "mpox_who_emergency");
    assert!(active[0].active);
    assert!(!active[0].activated_at.is_empty());

    let audit = svc.list_audit(None, None, 10).await.expect("audit");
    assert!(audit.len() >= 2, "activation and beacon query: {audit:?}");
    assert!(audit.windows(2).all(|w| w[0].id > w[1].id), "newest first");
    let older = svc
        .list_audit(Some("mpox_who_emergency"), Some(audit[0].id), 10)
        .await
        .expect("page");
    assert!(older.iter().all(|e| e.id < audit[0].id));
    assert!(svc
        .list_audit(Some("other_policy"), None, 10)
        .await
        .expect("filter")
        .is_empty());

    svc.deactivate(
        &DeactivateRequest {
            policy: "mpox_who_emergency".into(),
            reason: "contained".into(),
        },
        "ops@lab.org",
    )
    .await
    .expect("deactivate");
    assert!(svc.list_activations(true, 10).await.unwrap().is_empty());
    let all = svc.list_activations(false, 10).await.unwrap();
    assert_eq!(all[0].deactivation_reason.as_deref(), Some("contained"));
    assert!(svc
        .list_download_approvals(None, 10)
        .await
        .unwrap()
        .is_empty());
}

/// Recipient matching is by issuer host, not substring.
#[tokio::test]
async fn test_emergency_access_rejects_lookalike_issuers() {
    let svc = sqlite_service(vec![mpox_policy()]).await;
    svc.activate(&ActivateRequest {
        policy: "mpox_who_emergency".into(),
        activated_by: "ops@lab.org".into(),
    })
    .await
    .expect("activate");
    assert!(svc
        .emergency_beacon_access("https://login.who.int/realms/emergency", "Monkeypox virus")
        .await
        .unwrap());
    assert!(!svc
        .emergency_beacon_access("https://who.int.attacker.example", "Monkeypox virus")
        .await
        .unwrap());
    assert!(!svc
        .emergency_beacon_access("https://attacker.example/?who.int", "Monkeypox virus")
        .await
        .unwrap());
}

/// Emergency recipients by verified affiliation (`role@institution`), so one broker can
/// carry several institutions. A subject string never matches a domain.
#[tokio::test]
async fn test_emergency_access_by_affiliation() {
    use ferrum_core::RecipientIdentity as R;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("../ferrum-embed/migrations")
        .run(&pool)
        .await
        .unwrap();
    ferrum_core::migrate::run_shared_migrations(&ferrum_core::FerrumPool::Sqlite(pool.clone()))
        .await
        .expect("shared migrations");
    let svc = ferrum_outbreak::OutbreakService::new(
        ferrum_core::FerrumPool::Sqlite(pool),
        ferrum_core::OutbreakConfig {
            enabled: true,
            policies: vec![ferrum_core::OutbreakPolicy {
                name: "cholera".into(),
                trigger_pathogen: "Vibrio cholerae".into(),
                emergency_recipients: vec!["ph-partner.example".into()],
                access_level: "beacon_only".into(),
                gisaid_auto_package: false,
            }],
        },
    );
    svc.activate(&ferrum_outbreak::ActivateRequest {
        policy: "cholera".into(),
        activated_by: "ops".into(),
    })
    .await
    .unwrap();
    let broker = "https://broker.demo.example";

    let partner = [
        R::Issuer(broker),
        R::Subject("u-1"),
        R::Affiliation("member@ph-partner.example"),
    ];
    let m = svc
        .emergency_access(&partner, "Vibrio cholerae")
        .await
        .unwrap();
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].recipient, "ph-partner.example");
    assert_eq!(m[0].identity, "member@ph-partner.example");
    // Subdomain of the institution.
    let sub = [R::Affiliation("staff@lab.ph-partner.example")];
    assert_eq!(
        svc.emergency_access(&sub, "Vibrio cholerae")
            .await
            .unwrap()
            .len(),
        1
    );

    // Same broker, other institution: no access.
    let other = [
        R::Issuer(broker),
        R::Affiliation("researcher@university.example"),
    ];
    assert!(svc
        .emergency_access(&other, "Vibrio cholerae")
        .await
        .unwrap()
        .is_empty());
    // A chosen subject or a look-alike institution does not match the domain.
    let sneaky = [
        R::Subject("eve@ph-partner.example"),
        R::Affiliation("member@ph-partner.example.evil.example"),
        R::Affiliation("@ph-partner.example"),
    ];
    assert!(svc
        .emergency_access(&sneaky, "Vibrio cholerae")
        .await
        .unwrap()
        .is_empty());
    // Other organism: no access.
    assert!(svc
        .emergency_access(&partner, "Mycobacterium tuberculosis")
        .await
        .unwrap()
        .is_empty());
}

/// Until 22 Dec 2026 a package claimed ONT, "original" passage, "unknown" age, gender and
/// clade for every entry, and 2025-01-01 as the collection date when none was recorded.
#[test]
fn a_package_states_nothing_the_laboratory_did_not_record() {
    let row = PathogenPackageRow {
        drs_object_id: "01MAF8FZNJQV49BFHF2P677C52".into(),
        organism: "Vibrio cholerae".into(),
        storage_key: None,
        gisaid_metadata: Some(serde_json::json!({ "location": "Africa/KE" })),
    };
    let entry = GisaidEntry::from_package_row(&row, 0, Some("ACGT"));
    assert_eq!(entry.collection_date, "", "no date was recorded");
    assert_eq!(entry.host, "", "nobody said the host was human");
    assert_eq!(entry.sequencing_technology, None);
    assert_eq!(entry.passage, None);
    assert!(
        entry.virus_name.starts_with("Vibrio cholerae/Africa/KE/"),
        "the name says what is known, and claims no hCoV-19 scheme: {}",
        entry.virus_name
    );
    assert_eq!(
        entry.missing_required(),
        vec!["collection date", "host", "submitter"]
    );

    let archive = build_gisaid_package("cholera_ke", &[entry]).expect("package");
    let csv = read_from_archive(&archive, "gisaid_submission.csv");
    let row = csv.lines().nth(1).expect("one data row");
    let cells: Vec<&str> = row.split(',').collect();
    assert_eq!(cells.len(), 11, "one cell per column: {row}");
    for (i, column) in [
        (3, "passage details/history"),
        (7, "patient age"),
        (8, "gender"),
        (9, "clade"),
        (10, "sequencing technology"),
    ] {
        assert_eq!(cells[i], "", "{column} must be empty, not invented: {row}");
    }
    assert_eq!(cells[4], "", "collection date must be empty: {row}");
}

/// A laboratory's own text can hold a comma; a package must not shift its columns.
#[test]
fn a_comma_in_a_value_does_not_move_the_columns() {
    let entry = GisaidEntry {
        virus_name: "Vibrio cholerae/Africa/KE/1".into(),
        organism: "Vibrio cholerae".into(),
        collection_date: "2009-03-04".into(),
        location: "Africa/KE".into(),
        host: "Homo sapiens".into(),
        submitting_lab: "Kenya Medical Research Institute, Nairobi".into(),
        sequence: "ACGT".into(),
        ..Default::default()
    };
    let archive = build_gisaid_package("cholera_ke", &[entry]).expect("package");
    let csv = read_from_archive(&archive, "gisaid_submission.csv");
    let row = csv.lines().nth(1).expect("one data row");
    assert_eq!(row.split(',').count(), 11, "{row}");
    assert!(
        row.contains("Kenya Medical Research Institute Nairobi"),
        "{row}"
    );
}

fn read_from_archive(targz: &[u8], want: &str) -> String {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(targz));
    for entry in archive.entries().expect("entries") {
        let mut entry = entry.expect("entry");
        if entry.path().expect("path").display().to_string() == want {
            let mut out = String::new();
            std::io::Read::read_to_string(&mut entry, &mut out).expect("read");
            return out;
        }
    }
    panic!("{want} is not in the package");
}

/// Until 23 Dec 2026 every GISAID package Ferrum built carried the literal "NNNNATCGATCG"
/// under the isolate's name, because both callers passed it. A submission file whose whole
/// purpose is to be submitted must not contain bases nobody sequenced, so these four cases
/// hold the line: no sequence means no FASTA record, the package says it is not
/// submittable, a sequence that was given is written out, and a package whose entries all
/// have one says it can be submitted.
mod gisaid_sequences {
    use ferrum_outbreak::{build_gisaid_package, GisaidEntry, PathogenPackageRow};
    use std::io::Read;

    fn row() -> PathogenPackageRow {
        PathogenPackageRow {
            drs_object_id: "obj-1".into(),
            organism: "Vibrio cholerae".into(),
            // The row knows where the bytes are; no caller reads them yet, which is why
            // the sequence is absent rather than invented.
            storage_key: Some("drs/obj-1".into()),
            gisaid_metadata: Some(serde_json::json!({
                "virus_name": "hVC/NG/001/2026",
                "collection_date": "2026-02-19",
                "location": "Nigeria / Kwara",
                "host": "Homo sapiens",
                "submitting_lab": "Ilorin field laboratory",
            })),
        }
    }

    fn files(archive: &[u8]) -> std::collections::HashMap<String, String> {
        let gz = flate2::read::GzDecoder::new(archive);
        let mut tar = tar::Archive::new(gz);
        let mut out = std::collections::HashMap::new();
        for entry in tar.entries().expect("entries") {
            let mut entry = entry.expect("entry");
            let name = entry.path().expect("path").to_string_lossy().into_owned();
            let mut text = String::new();
            entry.read_to_string(&mut text).expect("read");
            out.insert(name, text);
        }
        out
    }

    #[test]
    fn no_sequence_means_no_fasta_record_and_no_claim_of_being_submittable() {
        let entry = GisaidEntry::from_package_row(&row(), 0, None);
        assert_eq!(entry.missing_required(), vec!["sequence"]);
        let archive = build_gisaid_package("klebsiella_ng_emergency", &[entry]).expect("package");
        let files = files(&archive);
        let fasta = files.get("sequences.fasta").expect("fasta");
        assert!(
            fasta.is_empty(),
            "a record without bases was written: {fasta:?}"
        );
        assert!(
            !fasta.contains("NNNN"),
            "invented bases are back: {fasta:?}"
        );
        let meta = files.get("metadata.txt").expect("metadata");
        assert!(meta.contains("entries_without_sequence=1"), "{meta}");
        assert!(meta.contains("submittable=no"), "{meta}");
        assert!(meta.contains("did not invent"), "{meta}");
        // The metadata row is still there: the draft is useful, it just says what it is.
        assert!(files
            .get("gisaid_submission.csv")
            .expect("csv")
            .contains("hVC/NG/001/2026"));
    }

    #[test]
    fn an_empty_string_is_the_same_as_no_sequence() {
        let entry = GisaidEntry::from_package_row(&row(), 0, Some("   "));
        assert_eq!(entry.missing_required(), vec!["sequence"]);
    }

    #[test]
    fn a_sequence_that_was_given_is_written_out_and_the_package_says_so() {
        let entry = GisaidEntry::from_package_row(&row(), 0, Some("ACGTACGTAA"));
        assert!(
            entry.missing_required().is_empty(),
            "{:?}",
            entry.missing_required()
        );
        let archive = build_gisaid_package("klebsiella_ng_emergency", &[entry]).expect("package");
        let files = files(&archive);
        let fasta = files.get("sequences.fasta").expect("fasta");
        assert!(fasta.contains(">hVC/NG/001/2026"), "{fasta}");
        assert!(fasta.contains("ACGTACGTAA"), "{fasta}");
        let meta = files.get("metadata.txt").expect("metadata");
        assert!(meta.contains("entries_without_sequence=0"), "{meta}");
        assert!(meta.contains("submittable=yes"), "{meta}");
    }

    #[test]
    fn one_entry_without_a_sequence_is_enough_to_say_not_submittable() {
        let with = GisaidEntry::from_package_row(&row(), 0, Some("ACGT"));
        let without = GisaidEntry::from_package_row(&row(), 1, None);
        let archive = build_gisaid_package("p", &[with, without]).expect("package");
        let files = files(&archive);
        let meta = files.get("metadata.txt").expect("metadata");
        assert!(meta.contains("entries=2"), "{meta}");
        assert!(meta.contains("entries_without_sequence=1"), "{meta}");
        assert!(meta.contains("submittable=no"), "{meta}");
        // Exactly one record, for the entry that has bases.
        assert_eq!(
            files
                .get("sequences.fasta")
                .expect("fasta")
                .matches('>')
                .count(),
            1
        );
    }
}
