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
