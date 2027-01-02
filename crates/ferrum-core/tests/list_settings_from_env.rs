// SPDX-License-Identifier: Apache-2.0
//! A list setting given as an environment variable. One test, one process: the environment is
//! shared, so this file holds nothing else.
use ferrum_core::config::FerrumConfig;

#[test]
fn a_list_is_one_text_in_the_environment() {
    let load = || FerrumConfig::load_from_sources(&[], "127.0.0.1:8080", true).expect("loads");
    let set = |v: [&str; 3]| {
        std::env::set_var("FERRUM_AUTH__TRUSTED_ISSUERS", v[0]);
        std::env::set_var("FERRUM_AUTH__PASSPORT_ENDPOINTS", v[1]);
        std::env::set_var("FERRUM_SECURITY__ALLOWED_ORIGINS", v[2]);
    };
    set([
        "https://za.example=https://za.example/jwks.json, https://ke.example=https://ke.example/k",
        "https://a.example/p,https://b.example/p",
        "https://ferrum.example",
    ]);
    let c = load();
    assert_eq!(c.auth.trusted_issuers.len(), 2);
    assert_eq!(c.auth.trusted_issuers[1].jwks_url, "https://ke.example/k");
    assert_eq!(c.auth.passport_endpoints.len(), 2);
    assert_eq!(
        c.security.as_ref().and_then(|s| s.allowed_origins.clone()),
        Some(vec!["https://ferrum.example".to_string()])
    );
    // `${VAR:-}` in Compose: set, and empty.
    set(["", "", ""]);
    let c = load();
    assert!(c.auth.trusted_issuers.is_empty());
    assert!(c.auth.passport_endpoints.is_empty());
    assert_eq!(
        c.security.as_ref().and_then(|s| s.allowed_origins.clone()),
        None
    );
}
