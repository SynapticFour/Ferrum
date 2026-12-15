// SPDX-License-Identifier: Apache-2.0
//! Ferrum + ga4gh-infra co-deploy: sign in at the broker and get a Passport (ADR-042).
//!
//! The broker login flow (`/login`, session cookie, mock IdP) belongs to ga4gh-infra,
//! not to a GA4GH specification, so it moved here from HelixTest `infra.rs`. HelixTest
//! takes the resulting Passport (`HELIXTEST_PASSPORT`) and checks that DRS accepts it.

use reqwest::header::{ACCEPT, COOKIE, LOCATION, SET_COOKIE};

/// Inputs for the `infra` suite and the `passport` command.
#[derive(Debug, Clone)]
pub struct InfraOptions {
    /// ga4gh-infra broker origin, e.g. `http://127.0.0.1:8180`.
    pub broker: String,
    /// Host the mock IdP is reachable on from where the checks run; the broker hands
    /// out its compose-internal name (`mock-idp:9100` / `mock-idp:9000`).
    pub mock_idp_host: String,
}

const SESSION_COOKIE: &str = "ga4gh_broker_rp_session=";

/// Run the broker sign-in against the mock IdP and return the Passport (access token).
pub async fn broker_passport(
    http: &reqwest::Client,
    opts: &InfraOptions,
) -> Result<String, String> {
    let broker = opts.broker.trim_end_matches('/');
    let login = http
        .get(format!("{broker}/login"))
        .header(ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| format!("broker /login: {e}"))?;
    if !login.status().is_success() {
        return Err(format!("broker /login HTTP {}", login.status()));
    }
    let cookie = login
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(SESSION_COOKIE))
        .and_then(|v| v.split(';').next())
        .map(str::to_string)
        .ok_or("broker /login set no session cookie")?;
    let body: serde_json::Value = login.json().await.map_err(|e| e.to_string())?;
    let auth_url = body["authorization_url"]
        .as_str()
        .ok_or("broker /login returned no authorization_url")?
        .replace("mock-idp:9100", &opts.mock_idp_host)
        .replace("mock-idp:9000", &opts.mock_idp_host);

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let authorize = no_redirect
        .get(&auth_url)
        .send()
        .await
        .map_err(|e| format!("mock IdP authorize: {e}"))?;
    if !authorize.status().is_redirection() {
        return Err(format!(
            "mock IdP authorize: expected a redirect, got {}",
            authorize.status()
        ));
    }
    let callback = authorize
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .ok_or("mock IdP authorize: no Location header")?
        .to_string();

    let cb = http
        .get(&callback)
        .header(ACCEPT, "application/json")
        .header(COOKIE, cookie)
        .send()
        .await
        .map_err(|e| format!("broker callback: {e}"))?;
    if !cb.status().is_success() {
        return Err(format!("broker callback HTTP {}", cb.status()));
    }
    let v: serde_json::Value = cb.json().await.map_err(|e| e.to_string())?;
    v["access_token"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "broker callback returned no access_token".to_string())
}
