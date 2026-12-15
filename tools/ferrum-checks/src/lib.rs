// SPDX-License-Identifier: Apache-2.0
//! Black-box checks of Ferrum-only endpoints (ADR-042).
//!
//! HelixTest checks GA4GH specifications. Everything Ferrum adds on top (`/api/v1/...`:
//! ingest, reference registry, Outbreak Mode, residency audit, federation) is checked
//! here, versioned with the API it tests. Each suite talks to a running gateway over
//! HTTP only.

use serde::Serialize;
use serde_json::{json, Value};

pub mod crypt4gh;
pub mod infra;

pub use crate::crypt4gh::Crypt4ghOptions;
pub use crate::infra::InfraOptions;

/// Synthetic POD5-like stub (no ONT hardware required).
pub const ONT_FIXTURE: &[u8] = include_bytes!("../fixtures/synthetic_ont_file.pod5.stub");
/// Organism the `ont` suite ingests and then finds through the Beacon.
pub const ONT_ORGANISM: &str = "Plasmodium falciparum";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Suite {
    References,
    Ont,
    Outbreak,
    Federation,
    Crypt4gh,
    Infra,
}

impl Suite {
    pub const ALL: [Suite; 6] = [
        Suite::References,
        Suite::Ont,
        Suite::Outbreak,
        Suite::Federation,
        Suite::Crypt4gh,
        Suite::Infra,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Suite::References => "references",
            Suite::Ont => "ont",
            Suite::Outbreak => "outbreak",
            Suite::Federation => "federation",
            Suite::Crypt4gh => "crypt4gh",
            Suite::Infra => "infra",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Fail,
    Skip,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    pub suite: Suite,
    pub name: String,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl CheckResult {
    fn new(suite: Suite, name: &str, status: Status, detail: Option<String>) -> Self {
        Self {
            suite,
            name: name.to_string(),
            status,
            detail,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Gateway origin, e.g. `http://127.0.0.1:8080`.
    pub base: String,
    /// Second gateway for the federation suite.
    pub peer: Option<String>,
    /// Bearer token sent with every request (ingest, outbreak and audit need one when
    /// authentication is on).
    pub bearer: Option<String>,
    /// Minimum number of seeded reference genomes.
    pub min_references: usize,
    /// `crypt4gh` suite inputs; the suite skips without them.
    pub crypt4gh: Option<Crypt4ghOptions>,
    /// `infra` suite inputs (ga4gh-infra broker); the suite skips without them.
    pub infra: Option<InfraOptions>,
    /// DRS object the `infra` suite reads with the broker Passport.
    pub passport_object_id: String,
    /// Configured Outbreak Mode policy for the `outbreak` suite; the suite skips without it.
    pub outbreak_policy: Option<String>,
}

struct Ctx<'a> {
    http: reqwest::Client,
    opts: &'a Options,
    out: Vec<CheckResult>,
    suite: Suite,
}

impl Ctx<'_> {
    fn url(&self, path: &str) -> String {
        format!("{}{}", self.opts.base.trim_end_matches('/'), path)
    }

    fn auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.opts.bearer.as_deref() {
            Some(t) if !t.is_empty() => req.bearer_auth(t),
            _ => req,
        }
    }

    fn pass(&mut self, name: &str) {
        self.out
            .push(CheckResult::new(self.suite, name, Status::Pass, None));
    }

    fn fail(&mut self, name: &str, detail: impl std::fmt::Display) {
        self.out.push(CheckResult::new(
            self.suite,
            name,
            Status::Fail,
            Some(detail.to_string()),
        ));
    }

    fn skip(&mut self, name: &str, detail: impl std::fmt::Display) {
        self.out.push(CheckResult::new(
            self.suite,
            name,
            Status::Skip,
            Some(detail.to_string()),
        ));
    }

    /// Send, require 2xx and a JSON body. Returns the body and response headers.
    async fn json(
        &self,
        req: reqwest::RequestBuilder,
    ) -> Result<(Value, reqwest::header::HeaderMap), String> {
        let resp = self.auth(req).send().await.map_err(|e| e.to_string())?;
        let status = resp.status();
        let headers = resp.headers().clone();
        let text = resp.text().await.map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(format!("HTTP {status}: {}", truncate(&text)));
        }
        let v = serde_json::from_str(&text)
            .map_err(|e| format!("invalid JSON ({e}): {}", truncate(&text)))?;
        Ok((v, headers))
    }
}

fn truncate(s: &str) -> String {
    let mut out: String = s.chars().take(300).collect();
    if s.chars().count() > 300 {
        out.push('…');
    }
    out
}

/// Run the given suites against `opts.base` and return every result in order.
pub async fn run(suites: &[Suite], opts: &Options) -> Vec<CheckResult> {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .expect("http client");
    let mut ctx = Ctx {
        http,
        opts,
        out: Vec::new(),
        suite: Suite::References,
    };
    for &suite in suites {
        ctx.suite = suite;
        match suite {
            Suite::References => references(&mut ctx).await,
            Suite::Ont => ont(&mut ctx).await,
            Suite::Outbreak => outbreak(&mut ctx).await,
            Suite::Federation => federation(&mut ctx).await,
            Suite::Crypt4gh => crypt4gh_suite(&mut ctx).await,
            Suite::Infra => infra_suite(&mut ctx).await,
        }
    }
    ctx.out
}

async fn references(ctx: &mut Ctx<'_>) {
    let name = "references: GET /api/v1/references lists the seeded registry";
    let req = ctx.http.get(ctx.url("/api/v1/references"));
    match ctx.json(req).await {
        Ok((v, _)) => match v.as_array().map(Vec::len) {
            Some(n) if n >= ctx.opts.min_references => ctx.pass(name),
            Some(n) => ctx.fail(
                name,
                format!(
                    "expected at least {} entries, got {n}",
                    ctx.opts.min_references
                ),
            ),
            None => ctx.fail(
                name,
                format!("expected a JSON array, got {}", truncate(&v.to_string())),
            ),
        },
        Err(e) => ctx.fail(name, e),
    }
}

async fn ont(ctx: &mut Ctx<'_>) {
    let ont_meta = json!({
        "format": "pod5",
        "source_path": "/data/synthetic_ont_file.pod5.stub",
        "run_id": "ferrum-checks-ont-run",
        "sample_id": "sample-1",
        "organism": ONT_ORGANISM,
        "dorado_basecalled": false,
        "quality_metrics": { "mean_qscore": 12.5, "read_count": 100, "n50": 1000 }
    });
    let part = reqwest::multipart::Part::bytes(ONT_FIXTURE.to_vec())
        .file_name("synthetic_ont_file.pod5.stub")
        .mime_str("application/octet-stream")
        .expect("static mime");
    let form = reqwest::multipart::Form::new()
        .text("ont_metadata", ont_meta.to_string())
        .part("file", part);

    let ingest = "ont: POST /api/v1/ingest/ont creates a DRS object";
    let req = ctx.http.post(ctx.url("/api/v1/ingest/ont")).multipart(form);
    let id = match ctx.json(req).await {
        Ok((v, _)) => match v
            .get("object_id")
            .or_else(|| v.get("drs_object_id"))
            .and_then(Value::as_str)
        {
            Some(id) => {
                ctx.pass(ingest);
                id.to_string()
            }
            None => {
                ctx.fail(
                    ingest,
                    format!("no object_id in {}", truncate(&v.to_string())),
                );
                return;
            }
        },
        Err(e) => {
            ctx.fail(ingest, e);
            return;
        }
    };

    // The object itself is GA4GH DRS; `ont_metrics` is the Ferrum field on it.
    let metrics = "ont: DRS object carries ont_metrics";
    let req = ctx
        .http
        .get(ctx.url(&format!("/ga4gh/drs/v1/objects/{}", encode_segment(&id))));
    match ctx.json(req).await {
        Ok((v, _)) if v.get("ont_metrics").is_some_and(|m| !m.is_null()) => ctx.pass(metrics),
        Ok((v, _)) => ctx.fail(
            metrics,
            format!("missing ont_metrics: {}", truncate(&v.to_string())),
        ),
        Err(e) => ctx.fail(metrics, e),
    }

    // Beacon v2 alphanumeric filter (ADR-042 form), no deprecation headers expected.
    let beacon = "ont: Beacon organism filter finds the ingested sample";
    let body = json!({
        "meta": { "apiVersion": "v2.0.0" },
        "query": {
            "filters": [{ "id": "organism", "operator": "=", "value": ONT_ORGANISM }],
            "requestParameters": {}
        }
    });
    let req = ctx
        .http
        .post(ctx.url("/ga4gh/beacon/v2/g_variants"))
        .json(&body);
    match ctx.json(req).await {
        Ok((v, headers)) => {
            if v["responseSummary"]["exists"] != true {
                ctx.fail(
                    beacon,
                    format!(
                        "responseSummary.exists not true: {}",
                        truncate(&v.to_string())
                    ),
                );
            } else if headers.contains_key("deprecation") {
                ctx.fail(beacon, "spec filter answered with a Deprecation header");
            } else {
                ctx.pass(beacon);
            }
        }
        Err(e) => ctx.fail(beacon, e),
    }
}

async fn outbreak(ctx: &mut Ctx<'_>) {
    let Some(policy) = ctx.opts.outbreak_policy.clone() else {
        ctx.skip(
            "outbreak: activate, read API, deactivate",
            "set --outbreak-policy (FERRUM_OUTBREAK_POLICY) to a configured policy, and --bearer to an outbreak_activator token",
        );
        return;
    };
    let activate = "outbreak: POST /api/v1/outbreak/activate";
    let body = json!({ "policy": policy, "activated_by": "ferrum-checks" });
    let req = ctx
        .http
        .post(ctx.url("/api/v1/outbreak/activate"))
        .json(&body);
    match ctx.json(req).await {
        Ok((v, _)) if v.get("active").and_then(Value::as_bool) == Some(true) => ctx.pass(activate),
        Ok((v, _)) => {
            ctx.fail(
                activate,
                format!("unexpected response: {}", truncate(&v.to_string())),
            );
            return;
        }
        Err(e) => {
            ctx.fail(activate, e);
            return;
        }
    }

    let policies = "outbreak: GET /api/v1/outbreak/policies shows the policy active";
    let req = ctx.http.get(ctx.url("/api/v1/outbreak/policies"));
    match ctx.json(req).await {
        Ok((v, _)) => {
            let active = v["policies"].as_array().is_some_and(|ps| {
                ps.iter()
                    .any(|p| p["name"] == policy.as_str() && p["active"] == true)
            });
            if active {
                ctx.pass(policies)
            } else {
                ctx.fail(policies, truncate(&v.to_string()))
            }
        }
        Err(e) => ctx.fail(policies, e),
    }

    let audit_list = "outbreak: GET /api/v1/outbreak/audit lists the activation";
    let req = ctx.http.get(ctx.url(&format!(
        "/api/v1/outbreak/audit?policy={}&limit=20",
        encode_segment(&policy)
    )));
    match ctx.json(req).await {
        Ok((v, _)) if v["entries"].as_array().is_some_and(|e| !e.is_empty()) => {
            ctx.pass(audit_list)
        }
        Ok((v, _)) => ctx.fail(audit_list, truncate(&v.to_string())),
        Err(e) => ctx.fail(audit_list, e),
    }

    let deactivate = "outbreak: POST /api/v1/outbreak/deactivate";
    let body = json!({ "policy": policy, "reason": "ferrum-checks outbreak suite" });
    let req = ctx
        .http
        .post(ctx.url("/api/v1/outbreak/deactivate"))
        .json(&body);
    match ctx.json(req).await {
        Ok(_) => ctx.pass(deactivate),
        Err(e) => ctx.fail(deactivate, e),
    }

    let audit = "outbreak: residency audit chain is valid";
    let req = ctx.http.get(ctx.url("/api/v1/audit/residency/verify"));
    match ctx.json(req).await {
        Ok((v, _)) if v.get("chain_valid").and_then(Value::as_bool) == Some(true) => {
            ctx.pass(audit)
        }
        Ok((v, _)) => ctx.fail(
            audit,
            format!("chain_valid not true: {}", truncate(&v.to_string())),
        ),
        Err(e) => ctx.fail(audit, e),
    }
}

async fn federation(ctx: &mut Ctx<'_>) {
    let Some(peer) = ctx.opts.peer.clone() else {
        ctx.skip(
            "federation: peer query",
            "set --peer (or FERRUM_PEER_URL) to a second Ferrum gateway",
        );
        return;
    };
    let query = "referenceName=1&start=1000&referenceBases=A&alternateBases=T";

    let local = "federation: GET /api/v1/beacon/federated/g_variants on the local gateway";
    let req = ctx
        .http
        .get(ctx.url(&format!("/api/v1/beacon/federated/g_variants?{query}")));
    match ctx.json(req).await {
        Ok(_) => ctx.pass(local),
        Err(e) => ctx.fail(local, e),
    }

    let remote = "federation: peer answers a Beacon query";
    let req = ctx.http.get(format!(
        "{}/ga4gh/beacon/v2/g_variants?{query}",
        peer.trim_end_matches('/')
    ));
    match ctx.json(req).await {
        Ok((v, _)) if v.get("responseSummary").is_some() => ctx.pass(remote),
        Ok((v, _)) => ctx.fail(
            remote,
            format!("no responseSummary: {}", truncate(&v.to_string())),
        ),
        Err(e) => ctx.fail(remote, e),
    }
}

async fn crypt4gh_suite(ctx: &mut Ctx<'_>) {
    let Some(c) = ctx.opts.crypt4gh.clone() else {
        ctx.skip(
            "crypt4gh: re-wrap on DRS delivery",
            "set --crypt4gh-key (CRYPT4GH_CLIENT_SECRET_KEY_PATH) and --crypt4gh-object",
        );
        return;
    };
    let rewrap =
        "crypt4gh: DRS delivery re-wrapped for X-Crypt4GH-Public-Key decrypts with the client key";
    let secret = match crate::crypt4gh::load_secret_key(&c) {
        Ok(k) => k,
        Err(e) => return ctx.fail(rewrap, e),
    };
    let pk = match crate::crypt4gh::public_key_b64(&c, &secret) {
        Ok(k) => k,
        Err(e) => return ctx.fail(rewrap, e),
    };
    let id = encode_segment(&c.object_id);
    let req = ctx
        .http
        .get(ctx.url(&format!("/ga4gh/drs/v1/objects/{id}")));
    let drs = match ctx.json(req).await {
        Ok((v, _)) => v,
        Err(e) => return ctx.fail(rewrap, format!("DRS object {}: {e}", c.object_id)),
    };
    let access = match crate::crypt4gh::pick_access_url(&drs) {
        Ok(u) => u,
        Err(e) => return ctx.fail(rewrap, e),
    };
    let ciphertext = match get_with_key(ctx, &access, &pk).await {
        Ok(b) => b,
        Err(e) => return ctx.fail(rewrap, e),
    };
    if !crate::crypt4gh::is_crypt4gh(&ciphertext) {
        return ctx.fail(
            rewrap,
            format!("body is not Crypt4GH ({} bytes)", ciphertext.len()),
        );
    }
    let plaintext = match crate::crypt4gh::decrypt(&ciphertext, &secret) {
        Ok(p) => p,
        Err(e) => return ctx.fail(rewrap, format!("{e} (wrong key or not re-wrapped)")),
    };
    let hash = crate::crypt4gh::sha256_hex(&plaintext);
    match crate::crypt4gh::drs_sha256(&drs) {
        Some(expected) if !expected.eq_ignore_ascii_case(&hash) => {
            return ctx.fail(
                rewrap,
                format!("decrypted SHA-256 {hash} differs from the DRS checksum {expected}"),
            )
        }
        _ => ctx.pass(rewrap),
    }

    let plain = "crypt4gh: node-decrypted stream matches the re-wrapped plaintext";
    let plain_url = c
        .plain_url
        .clone()
        .unwrap_or_else(|| ctx.url(&format!("/api/v1/drs/objects/{id}/stream")));
    let resp = match ctx.auth(ctx.http.get(&plain_url)).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => return ctx.fail(plain, format!("HTTP {} for {plain_url}", r.status())),
        Err(e) => return ctx.fail(plain, e),
    };
    match crate::crypt4gh::body_capped(resp).await {
        Ok(b) if crate::crypt4gh::is_crypt4gh(&b) => ctx.skip(
            plain,
            "the stream serves ciphertext (crypt4gh_decrypt_stream off); nothing to compare",
        ),
        Ok(b) if crate::crypt4gh::sha256_hex(&b) == hash => ctx.pass(plain),
        Ok(b) => ctx.fail(
            plain,
            format!(
                "SHA-256 {} of the plain stream differs from the re-wrapped plaintext {hash}",
                crate::crypt4gh::sha256_hex(&b)
            ),
        ),
        Err(e) => ctx.fail(plain, e),
    }
}

/// GET with `X-Crypt4GH-Public-Key`; follows one DRS access JSON (`{"url": …}`).
async fn get_with_key(ctx: &Ctx<'_>, url: &str, pk: &str) -> Result<Vec<u8>, String> {
    let mut target = crate::crypt4gh::rebase_gateway_url(url, &ctx.opts.base);
    for _ in 0..2 {
        let resp = ctx
            .auth(ctx.http.get(&target))
            .header(crate::crypt4gh::HEADER, pk)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {} for {target}", resp.status()));
        }
        let body = crate::crypt4gh::body_capped(resp).await?;
        match crate::crypt4gh::access_json_url(&body) {
            Some(next) => target = crate::crypt4gh::rebase_gateway_url(&next, &ctx.opts.base),
            None => return Ok(body),
        }
    }
    Err(format!("access URL {url} did not lead to bytes"))
}

async fn infra_suite(ctx: &mut Ctx<'_>) {
    let Some(i) = ctx.opts.infra.clone() else {
        ctx.skip(
            "infra: broker sign-in",
            "set --broker (GA4GH_BROKER_URL) for a Ferrum + ga4gh-infra co-deploy",
        );
        return;
    };
    let login = "infra: ga4gh-infra broker sign-in issues a Passport";
    let passport = match crate::infra::broker_passport(&ctx.http, &i).await {
        Ok(p) => {
            ctx.pass(login);
            p
        }
        Err(e) => return ctx.fail(login, e),
    };
    let drs = "infra: Ferrum DRS accepts the broker Passport";
    let url = ctx.url(&format!(
        "/ga4gh/drs/v1/objects/{}",
        encode_segment(&ctx.opts.passport_object_id)
    ));
    match ctx.http.get(&url).bearer_auth(&passport).send().await {
        Ok(r) if r.status().is_success() => ctx.pass(drs),
        Ok(r) => ctx.fail(drs, format!("HTTP {} for {url}", r.status())),
        Err(e) => ctx.fail(drs, e),
    }
}

/// Percent-encode one path segment (DRS ids may contain `/` or `:`).
pub fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// True when any result failed (skips do not count).
pub fn any_failed(results: &[CheckResult]) -> bool {
    results.iter().any(|r| r.status == Status::Fail)
}

/// Plain-text report, one line per check.
pub fn table(results: &[CheckResult]) -> String {
    let mut s = String::new();
    for r in results {
        let tag = match r.status {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
            Status::Skip => "SKIP",
        };
        s.push_str(&format!("{tag}  {}", r.name));
        if let Some(d) = &r.detail {
            s.push_str(&format!("\n      {d}"));
        }
        s.push('\n');
    }
    let count = |st| results.iter().filter(|r| r.status == st).count();
    s.push_str(&format!(
        "\n{} passed, {} failed, {} skipped\n",
        count(Status::Pass),
        count(Status::Fail),
        count(Status::Skip)
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_reserved_characters() {
        assert_eq!(encode_segment("drs:abc/1"), "drs%3Aabc%2F1");
        assert_eq!(encode_segment("A-z_0.~"), "A-z_0.~");
    }

    #[test]
    fn skips_do_not_fail_the_run() {
        let r = vec![
            CheckResult::new(Suite::Ont, "a", Status::Pass, None),
            CheckResult::new(Suite::Outbreak, "b", Status::Skip, Some("off".into())),
        ];
        assert!(!any_failed(&r));
        assert!(table(&r).contains("1 passed, 0 failed, 1 skipped"));
    }
}
