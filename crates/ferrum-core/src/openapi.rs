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
