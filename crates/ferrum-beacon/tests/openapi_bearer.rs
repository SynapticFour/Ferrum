// SPDX-License-Identifier: Apache-2.0

//! Swagger UI shows "Authorize" only when the spec declares a security scheme.
use utoipa::OpenApi;

#[test]
fn openapi_declares_optional_bearer_auth() {
    let json = serde_json::to_value(ferrum_beacon::BeaconApiDoc::openapi()).expect("serialize");
    assert_eq!(
        json["components"]["securitySchemes"]["bearerAuth"]["scheme"],
        "bearer"
    );
    let security = json["security"].as_array().expect("security");
    assert!(security.iter().any(|r| r.get("bearerAuth").is_some()));
    assert!(security.iter().any(|r| r == &serde_json::json!({})));
}
