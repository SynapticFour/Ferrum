// SPDX-License-Identifier: Apache-2.0

//! Shared OpenAPI pieces for the GA4GH crates.
//!
//! Every Ferrum `openapi.json` declares the GA4GH Passport as an optional HTTP
//! bearer token, so Swagger UI shows an **Authorize** button. Anonymous calls stay
//! possible where the handler allows them (service-info, Beacon, TRS reads): the
//! second, empty security requirement means "no credentials".

use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityRequirement, SecurityScheme};
use utoipa::openapi::{Components, OpenApi};
use utoipa::Modify;

/// Name of the security scheme in `components.securitySchemes`.
pub const BEARER_SCHEME: &str = "bearerAuth";

/// `#[openapi(modifiers(&ferrum_core::openapi::BearerAuth))]`
pub struct BearerAuth;

impl Modify for BearerAuth {
    fn modify(&self, openapi: &mut OpenApi) {
        let components = openapi.components.get_or_insert_with(Components::new);
        components.add_security_scheme(
            BEARER_SCHEME,
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("JWT")
                    .description(Some(
                        "GA4GH Passport (JWT) from the AAI broker. Optional for public reads.",
                    ))
                    .build(),
            ),
        );
        openapi.security = Some(vec![
            SecurityRequirement::new(BEARER_SCHEME, Vec::<String>::new()),
            SecurityRequirement::default(),
        ]);
    }
}

/// Copy a registered schema onto every local name that cites it.
///
/// A field written as `ferrum_core::Checksum` in another crate becomes the
/// reference `ferrum_core.Checksum`, while `components(schemas(...))` records
/// the type as `Checksum`. Swagger UI then reports a missing schema. The same
/// split happens the other way. This copies the existing schema under the
/// missing name. It does not invent a schema that was never registered.
pub fn publish_openapi(mut spec: OpenApi) -> OpenApi {
    let value = serde_json::to_value(&spec).expect("serialize OpenAPI");
    let mut wanted = Vec::new();
    collect_schema_refs(&value, &mut wanted);
    let Some(components) = spec.components.as_mut() else {
        return spec;
    };
    let existing: Vec<String> = components.schemas.keys().cloned().collect();
    let mut additions = Vec::new();
    for name in wanted {
        if components.schemas.contains_key(&name) {
            continue;
        }
        if let Some((_, short)) = name.rsplit_once('.') {
            if let Some(src) = components.schemas.get(short) {
                additions.push((name, src.clone()));
            }
            continue;
        }
        let matches: Vec<&String> = existing
            .iter()
            .filter(|key| {
                key.rsplit_once('.')
                    .is_some_and(|(_, type_name)| type_name == name)
            })
            .collect();
        if matches.len() == 1 {
            if let Some(src) = components.schemas.get(matches[0].as_str()) {
                additions.push((name, src.clone()));
            }
        }
    }
    for (name, schema) in additions {
        components.schemas.entry(name).or_insert(schema);
    }
    spec
}

/// Local `#/components/schemas/` names that this document cites and does not define.
pub fn unresolved_schema_refs(spec: &OpenApi) -> Vec<String> {
    let value = serde_json::to_value(spec).expect("serialize OpenAPI");
    let mut wanted = Vec::new();
    collect_schema_refs(&value, &mut wanted);
    let mut missing = Vec::new();
    for name in wanted {
        let present = spec
            .components
            .as_ref()
            .is_some_and(|components| components.schemas.contains_key(&name));
        if !present {
            missing.push(name);
        }
    }
    missing.sort();
    missing.dedup();
    missing
}

/// Ferrum-only operations of a service, as `(method, path)` with the path as written in
/// its utoipa annotations (relative to the service prefix). ADR-042.
pub type ExtOperations = &'static [(&'static str, &'static str)];

/// Split one service document into the GA4GH part and the Ferrum-only part (ADR-042).
///
/// Operations listed in `ext` move to the second document. Each document keeps only
/// the component schemas its operations reach, so the GA4GH document does not list
/// Ferrum-only types.
pub fn split_spec_ext(spec: OpenApi, ext: ExtOperations) -> (OpenApi, OpenApi) {
    use utoipa::openapi::PathItemType;
    fn method(t: &PathItemType) -> &'static str {
        match t {
            PathItemType::Get => "get",
            PathItemType::Post => "post",
            PathItemType::Put => "put",
            PathItemType::Delete => "delete",
            PathItemType::Options => "options",
            PathItemType::Head => "head",
            PathItemType::Patch => "patch",
            PathItemType::Trace => "trace",
            PathItemType::Connect => "connect",
        }
    }
    let mut spec_doc = spec.clone();
    let mut ext_doc = spec;
    for (path, item) in spec_doc.paths.paths.iter_mut() {
        item.operations.retain(|t, _| {
            !ext.iter()
                .any(|(m, p)| *m == method(t) && *p == path.as_str())
        });
    }
    for (path, item) in ext_doc.paths.paths.iter_mut() {
        item.operations.retain(|t, _| {
            ext.iter()
                .any(|(m, p)| *m == method(t) && *p == path.as_str())
        });
    }
    for doc in [&mut spec_doc, &mut ext_doc] {
        doc.paths
            .paths
            .retain(|_, item| !item.operations.is_empty());
        prune_unreferenced_schemas(doc);
    }
    (spec_doc, ext_doc)
}

/// The GA4GH part only (for the runtime `/ga4gh/<product>/<version>/openapi.json`).
pub fn spec_only(spec: OpenApi, ext: ExtOperations) -> OpenApi {
    split_spec_ext(spec, ext).0
}

/// Drop component schemas that no path reaches (transitively).
fn prune_unreferenced_schemas(doc: &mut OpenApi) {
    let paths = serde_json::to_value(&doc.paths).expect("serialize paths");
    let Some(components) = doc.components.as_mut() else {
        return;
    };
    let mut keep = std::collections::BTreeSet::new();
    let mut queue = Vec::new();
    collect_schema_refs(&paths, &mut queue);
    while let Some(name) = queue.pop() {
        if keep.insert(name.clone()) {
            if let Some(schema) = components.schemas.get(&name) {
                let value = serde_json::to_value(schema).expect("serialize schema");
                collect_schema_refs(&value, &mut queue);
            }
        }
    }
    components.schemas.retain(|name, _| keep.contains(name));
}

fn collect_schema_refs(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::String(reference)) = map.get("$ref") {
                if let Some(name) = reference.strip_prefix("#/components/schemas/") {
                    if !name.is_empty() && !name.contains('/') {
                        out.push(name.to_string());
                    }
                }
            }
            for child in map.values() {
                collect_schema_refs(child, out);
            }
        }
        serde_json::Value::Array(items) => {
            for child in items {
                collect_schema_refs(child, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod split_tests {
    use super::*;

    #[test]
    fn splits_operations_and_prunes_schemas() {
        use utoipa::openapi::path::{OperationBuilder, PathItem, PathItemType};
        use utoipa::openapi::{
            ComponentsBuilder, ContentBuilder, ObjectBuilder, OpenApiBuilder, PathsBuilder, Ref,
            ResponseBuilder,
        };
        let op = |schema: Option<&str>| {
            let mut resp = ResponseBuilder::new().description("ok");
            if let Some(name) = schema {
                resp = resp.content(
                    "application/json",
                    ContentBuilder::new()
                        .schema(Ref::from_schema_name(name))
                        .build(),
                );
            }
            OperationBuilder::new()
                .response("200", resp.build())
                .build()
        };
        let mut objects = PathItem::new(PathItemType::Get, op(Some("Obj")));
        objects
            .operations
            .insert(PathItemType::Put, op(Some("Upd")));
        let doc = OpenApiBuilder::new()
            .paths(
                PathsBuilder::new()
                    .path("/objects/{id}", objects)
                    .path("/ingest", PathItem::new(PathItemType::Post, op(None))),
            )
            .components(Some(
                ComponentsBuilder::new()
                    .schema(
                        "Obj",
                        ObjectBuilder::new().property("c", Ref::from_schema_name("Chk")),
                    )
                    .schema("Chk", ObjectBuilder::new())
                    .schema("Upd", ObjectBuilder::new())
                    .build(),
            ))
            .build();
        let (spec, ext) = split_spec_ext(doc, &[("put", "/objects/{id}"), ("post", "/ingest")]);
        let spec = serde_json::to_value(spec).unwrap();
        let ext = serde_json::to_value(ext).unwrap();
        assert!(spec["paths"]["/objects/{id}"]["get"].is_object());
        assert!(spec["paths"]["/objects/{id}"].get("put").is_none());
        assert!(spec["paths"].get("/ingest").is_none());
        assert!(
            spec["components"]["schemas"]["Chk"].is_object(),
            "transitive ref kept"
        );
        assert!(spec["components"]["schemas"].get("Upd").is_none());
        assert!(ext["paths"]["/objects/{id}"]["put"].is_object());
        assert!(ext["paths"]["/objects/{id}"].get("get").is_none());
        assert!(ext["paths"]["/ingest"]["post"].is_object());
        assert!(ext["components"]["schemas"].get("Obj").is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use utoipa::openapi::OpenApiBuilder;

    #[test]
    fn adds_optional_bearer_scheme() {
        let mut doc = OpenApiBuilder::new().build();
        BearerAuth.modify(&mut doc);
        let json = serde_json::to_value(&doc).expect("serialize");
        assert_eq!(
            json["components"]["securitySchemes"]["bearerAuth"]["scheme"],
            "bearer"
        );
        let security = json["security"].as_array().expect("security array");
        assert_eq!(security.len(), 2);
        assert!(security[0].get("bearerAuth").is_some());
        assert_eq!(security[1], serde_json::json!({}));
    }
}
