// SPDX-License-Identifier: Apache-2.0

//! Build the committed OpenAPI documents from the same utoipa types as swagger-ui.
//!
//! ADR-042 keeps GA4GH paths to what each specification defines. The documents follow
//! the same line:
//!
//! - `ga4gh-<product>.openapi.json`: one per GA4GH product, only the operations that
//!   product's specification defines, at `/ga4gh/<product>/<version>`.
//! - `ferrum-api.openapi.json`: every Ferrum-only operation, at `/api/v1/...` (plus the
//!   Passport broker at `/passports/v1` and Cohorts at `/cohorts/v1`).
//! - `ferrum.openapi.json`: both merged, the whole implementation map of the gateway.

use utoipa::openapi::info::{ContactBuilder, InfoBuilder, LicenseBuilder};
use utoipa::openapi::{OpenApi, ServerBuilder};
use utoipa::OpenApi as OpenApiTrait;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const MAP_DESCRIPTION: &str = "Implementation map of the Ferrum gateway (utoipa dump): the GA4GH documents and the Ferrum API document merged. Source of truth for GA4GH DRS/WES/TES/TRS/Beacon/htsget is each standard’s published OpenAPI — see docs/GA4GH.md. Paths under /ga4gh/ carry only what the specification defines; Ferrum-only paths are under /api/v1/ (ADR-042). Not a replacement spec. Not official GA4GH certification. Auth is a deployment choice. Behavioral proof against the published specs is HelixTest.";

const FERRUM_API_DESCRIPTION: &str = "Ferrum-only HTTP API: operations that no GA4GH specification defines (ADR-042). DRS object management and ingest, WES provenance, TRS registration, Crypt4GH, the Passport broker and Cohorts. Not part of any GA4GH standard.";

/// One GA4GH product that Ferrum implements.
struct Product {
    key: &'static str,
    name: &'static str,
    spec_prefix: &'static str,
    ext_prefix: &'static str,
    spec_url: &'static str,
    doc: fn() -> OpenApi,
    ext: ferrum_core::openapi::ExtOperations,
}

fn products() -> [Product; 6] {
    [
        Product {
            key: "drs",
            name: "GA4GH DRS",
            spec_prefix: "/ga4gh/drs/v1",
            ext_prefix: "/api/v1/drs",
            spec_url: "https://ga4gh.github.io/data-repository-service-schemas/",
            doc: ferrum_drs_ext::DrsApiDoc::openapi,
            ext: ferrum_drs_ext::EXT_OPERATIONS,
        },
        Product {
            key: "wes",
            name: "GA4GH WES",
            spec_prefix: "/ga4gh/wes/v1",
            ext_prefix: "/api/v1/wes",
            spec_url: "https://ga4gh.github.io/workflow-execution-service-schemas/",
            doc: ferrum_wes::WesApiDoc::openapi,
            ext: ferrum_wes::EXT_OPERATIONS,
        },
        Product {
            key: "tes",
            name: "GA4GH TES",
            spec_prefix: "/ga4gh/tes/v1",
            ext_prefix: "/api/v1/tes",
            spec_url: "https://ga4gh.github.io/task-execution-service-schemas/",
            doc: ferrum_tes::TesApiDoc::openapi,
            ext: ferrum_tes::EXT_OPERATIONS,
        },
        Product {
            key: "trs",
            name: "GA4GH TRS",
            spec_prefix: "/ga4gh/trs/v2",
            ext_prefix: "/api/v1/trs",
            spec_url: "https://ga4gh.github.io/tool-registry-service-schemas/",
            doc: ferrum_trs::TrsApiDoc::openapi,
            ext: ferrum_trs::EXT_OPERATIONS,
        },
        Product {
            key: "beacon",
            name: "GA4GH Beacon v2",
            spec_prefix: "/ga4gh/beacon/v2",
            ext_prefix: "/api/v1/beacon",
            spec_url: "https://github.com/ga4gh-beacon/beacon-v2",
            doc: ferrum_beacon::BeaconApiDoc::openapi,
            ext: ferrum_beacon::EXT_OPERATIONS,
        },
        Product {
            key: "htsget",
            name: "GA4GH htsget",
            spec_prefix: "/ga4gh/htsget/v1",
            ext_prefix: "/api/v1/htsget",
            spec_url: "https://samtools.github.io/hts-specs/htsget.html",
            doc: ferrum_htsget::HtsgetApiDoc::openapi,
            ext: ferrum_htsget::EXT_OPERATIONS,
        },
    ]
}

fn prefix_paths(mut spec: OpenApi, prefix: &str) -> OpenApi {
    let old = std::mem::take(&mut spec.paths.paths);
    for (path, item) in old {
        let prefixed = if path.starts_with(prefix) {
            path
        } else {
            format!("{prefix}{path}")
        };
        spec.paths.paths.insert(prefixed, item);
    }
    spec
}

fn service_openapi(spec: OpenApi) -> OpenApi {
    ferrum_core::openapi::publish_openapi(spec)
}

fn finish(mut spec: OpenApi, title: &str, description: &str) -> OpenApi {
    spec.info = InfoBuilder::new()
        .title(title)
        .version(VERSION)
        .description(Some(description))
        .contact(Some(
            ContactBuilder::new()
                .name(Some("Synaptic Four"))
                .email(Some("contact@synapticfour.com"))
                .build(),
        ))
        .license(Some(
            LicenseBuilder::new()
                .name("Apache-2.0")
                .url(Some(
                    "https://github.com/SynapticFour/Ferrum/blob/main/LICENSE",
                ))
                .build(),
        ))
        .build();
    spec.servers = Some(vec![ServerBuilder::new()
        .url("/")
        .description(Some(
            "Paths are absolute from the Ferrum gateway origin (default http://127.0.0.1:8080).",
        ))
        .build()]);
    spec
}

/// The GA4GH document of one product and the Ferrum-only part of it, both gateway-prefixed.
fn split_product(p: &Product) -> (OpenApi, OpenApi) {
    let (spec, ext) = ferrum_core::openapi::split_spec_ext(service_openapi((p.doc)()), p.ext);
    (
        prefix_paths(spec, p.spec_prefix),
        prefix_paths(ext, p.ext_prefix),
    )
}

/// Ferrum-only services that have no GA4GH counterpart.
fn ferrum_only_services() -> Vec<(OpenApi, &'static str)> {
    vec![
        (
            service_openapi(ferrum_crypt4gh::Crypt4GhApiDoc::openapi()),
            "/api/v1/crypt4gh",
        ),
        (
            service_openapi(ferrum_passports::PassportsApiDoc::openapi()),
            "/passports/v1",
        ),
        (
            service_openapi(ferrum_cohorts::CohortApiDoc::openapi()),
            "/cohorts/v1",
        ),
    ]
}

/// `ga4gh-<product>.openapi.json`: only the operations that specification defines.
pub fn ga4gh_documents() -> Vec<(String, OpenApi)> {
    products()
        .iter()
        .map(|p| {
            let (spec, _) = split_product(p);
            let description = format!(
                "The {name} operations Ferrum implements, at the gateway path {prefix}. \
                 Only operations the specification defines are listed; Ferrum-only \
                 operations are in ferrum-api.openapi.json (ADR-042). The published \
                 specification is the source of truth: {url}. Not official GA4GH \
                 certification.",
                name = p.name,
                prefix = p.spec_prefix,
                url = p.spec_url,
            );
            (
                format!("ga4gh-{}.openapi.json", p.key),
                finish(spec, &format!("Ferrum — {}", p.name), &description),
            )
        })
        .collect()
}

/// `ferrum-api.openapi.json`: every Ferrum-only operation.
pub fn ferrum_api_openapi() -> OpenApi {
    let mut doc: Option<OpenApi> = None;
    let parts = products()
        .iter()
        .map(|p| split_product(p).1)
        .chain(
            ferrum_only_services()
                .into_iter()
                .map(|(spec, prefix)| prefix_paths(spec, prefix)),
        )
        .collect::<Vec<_>>();
    for part in parts {
        match doc.as_mut() {
            None => doc = Some(part),
            Some(d) => d.merge(part),
        }
    }
    finish(
        doc.expect("at least one service"),
        "Ferrum API",
        FERRUM_API_DESCRIPTION,
    )
}

/// `ferrum.openapi.json`: the whole gateway (GA4GH documents and Ferrum API merged).
pub fn ferrum_openapi() -> OpenApi {
    let mut docs = ga4gh_documents().into_iter().map(|(_, d)| d);
    let mut spec = docs.next().expect("drs");
    for d in docs {
        spec.merge(d);
    }
    spec.merge(ferrum_api_openapi());
    finish(spec, "Ferrum", MAP_DESCRIPTION)
}

fn to_json(spec: &OpenApi) -> String {
    let mut json = spec.to_pretty_json().expect("serialize OpenAPI");
    if !json.ends_with('\n') {
        json.push('\n');
    }
    json
}

/// Every committed document as `(file name, pretty JSON with trailing newline)`.
pub fn all_documents() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = ga4gh_documents()
        .iter()
        .map(|(name, doc)| (name.clone(), to_json(doc)))
        .collect();
    out.push((
        "ferrum-api.openapi.json".to_string(),
        to_json(&ferrum_api_openapi()),
    ));
    out.push((
        "ferrum.openapi.json".to_string(),
        to_json(&ferrum_openapi()),
    ));
    out
}

/// Pretty JSON of the merged map (the `ferrum.openapi.json` shape).
pub fn ferrum_openapi_json() -> String {
    to_json(&ferrum_openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(doc: &OpenApi) -> Vec<String> {
        doc.paths.paths.keys().cloned().collect()
    }

    #[test]
    fn dumps_gateway_prefixed_service_info() {
        let json = ferrum_openapi_json();
        for p in [
            "/ga4gh/drs/v1/service-info",
            "/ga4gh/wes/v1/service-info",
            "/ga4gh/htsget/v1/reads/service-info",
            "/api/v1/drs/ingest/file",
            "/api/v1/crypt4gh/service-info",
        ] {
            assert!(json.contains(p), "{p} missing");
        }
    }

    #[test]
    fn ga4gh_documents_carry_only_ga4gh_paths() {
        for (name, doc) in ga4gh_documents() {
            for p in paths(&doc) {
                assert!(p.starts_with("/ga4gh/"), "{name} lists {p}");
            }
            for p in paths(&doc) {
                for ferrum_only in ["/ingest/", "/provenance", "/stream", "/internal/register"] {
                    assert!(!p.contains(ferrum_only), "{name} lists {p}");
                }
            }
        }
    }

    #[test]
    fn ferrum_api_document_has_no_ga4gh_paths() {
        for p in paths(&ferrum_api_openapi()) {
            assert!(!p.starts_with("/ga4gh/"), "Ferrum API document lists {p}");
        }
    }

    #[test]
    fn drs_split_matches_routers() {
        let (_, drs) = ga4gh_documents().remove(0);
        let drs = serde_json::to_value(drs).unwrap();
        let obj = &drs["paths"]["/ga4gh/drs/v1/objects/{object_id}"];
        assert!(obj["get"].is_object());
        assert!(obj.get("put").is_none() && obj.get("delete").is_none());
        let api = serde_json::to_value(ferrum_api_openapi()).unwrap();
        let obj = &api["paths"]["/api/v1/drs/objects/{object_id}"];
        assert!(obj["put"].is_object() && obj["delete"].is_object());
        assert!(obj.get("get").is_none());
    }

    #[test]
    fn trs_descriptor_uses_spec_path() {
        let json = to_json(&ga4gh_documents().remove(3).1);
        assert!(json.contains(
            "/ga4gh/trs/v2/tools/{id}/versions/{version_id}/{descriptor_type}/descriptor"
        ));
    }

    #[test]
    fn every_document_resolves_local_schema_refs() {
        let mut docs = ga4gh_documents();
        docs.push(("ferrum-api.openapi.json".into(), ferrum_api_openapi()));
        docs.push(("ferrum.openapi.json".into(), ferrum_openapi()));
        for (name, doc) in docs {
            let missing = ferrum_core::openapi::unresolved_schema_refs(&doc);
            assert!(
                missing.is_empty(),
                "{name} cites undefined schemas: {missing:?}"
            );
        }
    }

    #[test]
    fn committed_documents_match_generator() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/openapi");
        for (name, json) in all_documents() {
            let committed = std::fs::read_to_string(dir.join(&name))
                .unwrap_or_else(|e| panic!("docs/openapi/{name}: {e} — run: make openapi"));
            assert_eq!(
                json, committed,
                "docs/openapi/{name} is stale — run: make openapi"
            );
        }
    }
}
