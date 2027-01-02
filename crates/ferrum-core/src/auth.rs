// SPDX-License-Identifier: Apache-2.0
//! Auth middleware: JWT validation (jsonwebtoken), GA4GH Passport extraction, Bearer + cookie. A07: revocation check.

use async_trait::async_trait;
use axum::{
    extract::Request,
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine;
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const VISA_ADMIN: &str = "ferrum:admin";
pub const VISA_OUTBREAK: &str = "ferrum:outbreak_activator";
pub const VISA_COLLECTOR: &str = "ferrum:collector";
pub const VISA_ANALYST: &str = "ferrum:analyst";
pub const VISA_SYNC_OPERATOR: &str = "ferrum:sync_operator";

/// Hub default: 1 hour. Field/offline nodes should set `jwks_cache_ttl_secs` (e.g. 7 days).
const DEFAULT_JWKS_CACHE_TTL: Duration = Duration::from_secs(3600);

/// Fail-closed unless config/env explicitly disables auth. Set at gateway startup.
static REQUIRE_AUTH_RUNTIME: AtomicBool = AtomicBool::new(true);

/// GA4GH Visa object (ga4gh_visa_v1 claim value).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisaObject {
    pub r#type: String,
    pub asserted: i64,
    pub value: String,
    pub source: String,
    #[serde(default)]
    pub conditions: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    pub by: Option<String>,
}

/// Decoded GA4GH Passport JWT claims (includes ga4gh_passport_v1 array of Visa JWTs).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PassportClaims {
    /// Standard: subject
    #[serde(default)]
    pub sub: Option<String>,
    /// Standard: issuer
    #[serde(default)]
    pub iss: Option<String>,
    /// Standard: expiration (seconds)
    #[serde(default)]
    pub exp: Option<i64>,
    /// Standard: issued at (seconds)
    #[serde(default)]
    pub iat: Option<i64>,
    /// Standard: JWT ID
    #[serde(default)]
    pub jti: Option<String>,
    /// GA4GH: array of Visa JWTs (compact serialization strings)
    #[serde(rename = "ga4gh_passport_v1", default)]
    pub ga4gh_passport_v1: Option<Vec<String>>,
    /// OAuth-style scope (HelixTest auth suite uses e.g. `drs.read`).
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub aud: Option<String>,
    /// Broker flat groups (AffiliationAndRole values the broker already verified).
    /// Used when clearinghouse cannot verify Visa Registry–issued JWTs (iss ≠ broker).
    #[serde(default)]
    pub groups: Option<Vec<String>>,
}

/// Claims stored in request extensions (set by auth middleware).
#[derive(Debug, Clone)]
pub enum AuthClaims {
    /// Standard JWT claims (e.g. from access token).
    Jwt {
        sub: String,
        iss: Option<String>,
        exp: i64,
        jti: Option<String>,
        scope: Option<String>,
        raw_token: Option<String>,
    },
    /// GA4GH Passport with decoded passport claims and optional decoded visas.
    Passport {
        claims: PassportClaims,
        visas: Vec<VisaObject>,
        raw_token: Option<String>,
    },
}

impl AuthClaims {
    /// Subject (user) identifier for access control (e.g. WES owner_sub, cohort membership).
    pub fn sub(&self) -> Option<&str> {
        match self {
            AuthClaims::Jwt { sub, .. } => Some(sub.as_str()),
            AuthClaims::Passport { claims, .. } => claims.sub.as_deref(),
        }
    }

    /// True if the token has the ferrum:admin role (Passport visas or broker groups).
    pub fn is_admin(&self) -> bool {
        self.has_field_visa(VISA_ADMIN) || self.has_group(VISA_ADMIN)
    }

    /// True if the token has the ferrum:outbreak_activator role (Passport visa or broker groups).
    pub fn is_outbreak_activator(&self) -> bool {
        self.has_field_visa(VISA_OUTBREAK) || self.has_group(VISA_OUTBREAK)
    }

    /// True if token may ingest field data (collector visa or admin).
    pub fn can_ingest(&self) -> bool {
        self.is_admin()
            || self.has_field_visa(VISA_COLLECTOR)
            || self.has_group(VISA_COLLECTOR)
            || self.has_scope(VISA_COLLECTOR)
    }

    /// True if token may run sync operations (sync operator or admin).
    pub fn can_sync(&self) -> bool {
        self.is_admin()
            || self.has_field_visa(VISA_SYNC_OPERATOR)
            || self.has_group(VISA_SYNC_OPERATOR)
            || self.has_scope(VISA_SYNC_OPERATOR)
    }

    /// True if token may query/analyze data (analyst, collector, or admin).
    pub fn can_analyze(&self) -> bool {
        self.is_admin()
            || self.has_field_visa(VISA_ANALYST)
            || self.has_field_visa(VISA_COLLECTOR)
            || self.has_group(VISA_ANALYST)
            || self.has_group(VISA_COLLECTOR)
            || self.has_scope(VISA_ANALYST)
            || self.has_scope(VISA_COLLECTOR)
    }

    fn has_field_visa(&self, visa_value: &str) -> bool {
        match self {
            AuthClaims::Jwt { .. } => false,
            AuthClaims::Passport { visas, .. } => visas.iter().any(|v| v.value == visa_value),
        }
    }

    /// Broker `groups` claim (verified AffiliationAndRole values flattened by ga4gh-infra).
    fn has_group(&self, value: &str) -> bool {
        match self {
            AuthClaims::Jwt { .. } => false,
            AuthClaims::Passport { claims, .. } => claims
                .groups
                .as_ref()
                .is_some_and(|g| g.iter().any(|v| v == value)),
        }
    }

    /// Passport issuer (iss claim) when available.
    pub fn issuer(&self) -> Option<&str> {
        match self {
            AuthClaims::Jwt { iss, .. } => iss.as_deref(),
            AuthClaims::Passport { claims, .. } => claims.iss.as_deref(),
        }
    }

    /// Subject or issuer identifier for outbreak emergency recipient matching.
    pub fn recipient_identity(&self) -> Option<&str> {
        self.issuer().or_else(|| self.sub())
    }

    /// Identities for matching Outbreak Mode `emergency_recipients`: issuer, subject, and
    /// verified affiliations (`AffiliationAndRole` visa values and broker groups).
    pub fn recipient_identities(&self) -> Vec<crate::hooks::RecipientIdentity<'_>> {
        use crate::hooks::RecipientIdentity as R;
        let mut ids = Vec::new();
        if let Some(iss) = self.issuer() {
            ids.push(R::Issuer(iss));
        }
        if let Some(sub) = self.sub() {
            ids.push(R::Subject(sub));
        }
        if let AuthClaims::Passport { claims, visas, .. } = self {
            for v in visas.iter().filter(|v| v.r#type == "AffiliationAndRole") {
                ids.push(R::Affiliation(v.value.as_str()));
            }
            for g in claims.groups.iter().flatten() {
                ids.push(R::Affiliation(g.as_str()));
            }
        }
        ids
    }

    /// True for the placeholder identity the auth layer injects when no token was sent and
    /// auth is not required. It is not a signed-in user (Beacon `registered` access, F11).
    pub fn is_injected_demo_user(&self) -> bool {
        matches!(
            self,
            AuthClaims::Jwt { sub, iss, raw_token: None, .. }
                if sub == "demo-user" && iss.as_deref() == Some("ferrum-demo")
        )
    }

    /// True if the token has ControlledAccessGrants visa for the given dataset (DRS access control).
    pub fn has_dataset_grant(&self, dataset_id: &str) -> bool {
        match self {
            AuthClaims::Jwt { .. } => false,
            AuthClaims::Passport { visas, .. } => visas
                .iter()
                .any(|v| v.r#type == "ControlledAccessGrants" && v.value == dataset_id),
        }
    }

    /// Grant check for published DRS objects (ADS UUID and/or `drs:{object_id}` visa scope).
    pub fn has_published_dataset_access(&self, ads_dataset_id: &str, object_id: &str) -> bool {
        if self.is_admin() {
            return true;
        }
        let drs_scope = format!("drs:{object_id}");
        self.has_dataset_grant(ads_dataset_id) || self.has_dataset_grant(&drs_scope)
    }

    /// True if JWT `scope` claim contains `required` (space or comma separated).
    pub fn has_scope(&self, required: &str) -> bool {
        match self {
            AuthClaims::Jwt { scope, .. } => scope.as_deref().is_some_and(|s| {
                s.split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|t| !t.is_empty())
                    .any(|t| t == required)
            }),
            AuthClaims::Passport { .. } => false,
        }
    }

    /// JWT ID for revocation (A07). None if token has no jti.
    pub fn jti(&self) -> Option<&str> {
        match self {
            AuthClaims::Jwt { jti, .. } => jti.as_deref(),
            AuthClaims::Passport { claims, .. } => claims.jti.as_deref(),
        }
    }

    /// Original Bearer token (for ADS introspection).
    pub fn raw_token(&self) -> Option<&str> {
        match self {
            AuthClaims::Jwt { raw_token, .. } => raw_token.as_deref(),
            AuthClaims::Passport { raw_token, .. } => raw_token.as_deref(),
        }
    }

    #[cfg(feature = "clearinghouse")]
    fn iat(&self) -> Option<i64> {
        match self {
            AuthClaims::Jwt { .. } => None,
            AuthClaims::Passport { claims, .. } => claims.iat,
        }
    }
}

/// A07: Token revocation check (e.g. against revoked_tokens table).
#[allow(clippy::double_must_use)] // async_trait + Clippy 1.99 false positive
#[async_trait]
pub trait RevocationCheck: Send + Sync {
    async fn is_revoked(&self, jti: &str) -> bool;
}

/// Revocation check using revoked_tokens table (Postgres).
pub struct RevokedTokensChecker {
    pool: sqlx::PgPool,
}

impl RevokedTokensChecker {
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl RevocationCheck for RevokedTokensChecker {
    async fn is_revoked(&self, jti: &str) -> bool {
        match sqlx::query_as::<_, (bool,)>("SELECT true FROM revoked_tokens WHERE jti = $1")
            .bind(jti)
            .fetch_optional(&self.pool)
            .await
        {
            Ok(row) => row.is_some(),
            Err(e) => {
                tracing::error!(error = %e, "revocation lookup failed; treating token as revoked");
                true
            }
        }
    }
}

/// Record the resolved `require_auth` flag from config (gateway startup).
pub fn set_require_auth_runtime(enabled: bool) {
    REQUIRE_AUTH_RUNTIME.store(enabled, Ordering::Relaxed);
}

fn env_require_auth() -> Option<bool> {
    let v = std::env::var("FERRUM_AUTH__REQUIRE_AUTH").ok()?;
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    Some(
        v.eq_ignore_ascii_case("true")
            || v == "1"
            || v.eq_ignore_ascii_case("yes")
            || v.eq_ignore_ascii_case("on"),
    )
}

/// True when auth is required. Env `FERRUM_AUTH__REQUIRE_AUTH` wins when set;
/// otherwise the runtime flag (default **true** / fail-closed).
///
/// Used by WES/DRS/TES handlers to reject anonymous callers.
pub fn require_auth_enabled() -> bool {
    env_require_auth().unwrap_or_else(|| REQUIRE_AUTH_RUNTIME.load(Ordering::Relaxed))
}

/// Env `FERRUM_AUTH__REQUIRE_AUTH` wins when set; otherwise `fallback` (typically config).
pub fn require_auth_from_env_or(fallback: bool) -> bool {
    env_require_auth().unwrap_or(fallback)
}

/// Best-effort client address for audit minimization (headers are client-controlled).
fn client_ip_hint(request: &Request) -> Option<String> {
    let headers = request.headers();
    headers
        .get("x-forwarded-for")
        .or_else(|| headers.get("x-real-ip"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or(s).trim().to_string())
        .or_else(|| {
            request
                .extensions()
                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                .map(|ci| ci.0.ip().to_string())
        })
}

/// Auth config used by the middleware (from FerrumConfig).
#[derive(Clone)]
pub struct AuthMiddlewareConfig {
    pub jwt_secret: Option<Vec<u8>>,
    pub issuer: Option<String>,
    pub jwks_url: Option<String>,
    /// Local JWKS JSON file (offline field rotation).
    pub jwks_file: Option<String>,
    pub jwks_cache_ttl: Duration,
    pub passport_endpoints: Vec<String>,
    /// When false, requests without a token get synthetic "demo-user" claims (for demo mode).
    pub require_auth: bool,
    /// A07: Max token age in hours (reject if iat too old). 0 = disable.
    pub max_token_age_hours: u32,
    /// A07: If set, token with matching jti is rejected (revoked).
    pub revocation_check: Option<Arc<dyn RevocationCheck + Send + Sync>>,
    /// When true, Passport visas are verified via ga4gh-clearinghouse (requires `clearinghouse` feature).
    pub use_clearinghouse: bool,
    /// Expected JWT `aud` (optional). When set, HS256 and Passport JWTs must match.
    pub audience: Option<String>,
    /// External ga4gh-infra mode. JWKS discovery runs only when this is true.
    pub external_mode: bool,
    /// Optional Visa Registry issuer to trust in addition to the Passport broker
    /// (`FERRUM_AUTH__VISA_ISSUER` + `FERRUM_AUTH__VISA_JWKS_URL`).
    pub visa_issuer: Option<String>,
    /// JWKS URL for [`Self::visa_issuer`] (Visa Registry `/jwks.json`).
    pub visa_jwks_url: Option<String>,
    /// N2: further Passport issuers this node trusts, each with its own JWKS.
    pub trusted_issuers: Vec<crate::config::TrustedIssuer>,
    /// Optional ADR-032 sink for `authorization_denied` residency events (set by the gateway).
    pub denied_audit: Option<Arc<dyn crate::DeniedAccessSink>>,
}

impl AuthMiddlewareConfig {
    pub fn from_crate_config(cfg: &crate::config::AuthConfig) -> Self {
        let jwks_url = cfg
            .jwks_url
            .clone()
            .or_else(|| std::env::var("FERRUM_AUTH__JWKS_URL").ok())
            .filter(|s| !s.is_empty());
        let issuer = cfg
            .issuer
            .clone()
            .or_else(|| std::env::var("FERRUM_AUTH__ISSUER").ok())
            .filter(|s| !s.is_empty());
        let jwks_file = cfg
            .jwks_file
            .clone()
            .or_else(|| std::env::var("FERRUM_AUTH__JWKS_FILE").ok())
            .filter(|s| !s.is_empty());
        let ttl_secs = std::env::var("FERRUM_AUTH__JWKS_CACHE_TTL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(cfg.jwks_cache_ttl_secs);
        let visa_issuer = cfg
            .visa_issuer
            .clone()
            .or_else(|| std::env::var("FERRUM_AUTH__VISA_ISSUER").ok())
            .filter(|s| !s.is_empty());
        let visa_jwks_url = cfg
            .visa_jwks_url
            .clone()
            .or_else(|| std::env::var("FERRUM_AUTH__VISA_JWKS_URL").ok())
            .filter(|s| !s.is_empty());
        // N2: the file's list, plus any from the environment. An unusable entry is dropped
        // by parse_trusted_issuers with a warning; the primary issuer is never duplicated.
        let mut trusted_issuers: Vec<crate::config::TrustedIssuer> = cfg
            .trusted_issuers
            .iter()
            .filter(|t| t.is_usable())
            .cloned()
            .collect();
        if let Ok(raw) = std::env::var("FERRUM_AUTH__TRUSTED_ISSUERS") {
            trusted_issuers.extend(crate::config::parse_trusted_issuers(&raw));
        }
        let primary = issuer
            .as_deref()
            .map(|i| i.trim_end_matches('/').to_string())
            .unwrap_or_default();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        trusted_issuers.retain(|t| {
            let iss = t.normalized_issuer();
            if iss == primary {
                return false;
            }
            seen.insert(iss)
        });
        Self {
            // An empty secret is no secret: `FERRUM_AUTH__JWT_SECRET=` (e.g. `${VAR:-}` in
            // Compose) must not turn on HS256 with an empty key.
            jwt_secret: cfg
                .jwt_secret
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.as_bytes().to_vec()),
            issuer,
            jwks_url,
            jwks_file,
            jwks_cache_ttl: Duration::from_secs(ttl_secs.max(60)),
            passport_endpoints: cfg.passport_endpoints.clone(),
            require_auth: cfg.require_auth,
            max_token_age_hours: cfg.max_token_age_hours,
            revocation_check: None,
            use_clearinghouse: cfg.clearinghouse || cfg.is_external(),
            audience: cfg
                .audience
                .clone()
                .or_else(|| std::env::var("FERRUM_AUTH__AUDIENCE").ok())
                .filter(|s| !s.is_empty()),
            external_mode: cfg.is_external(),
            visa_issuer,
            visa_jwks_url,
            trusted_issuers,
            denied_audit: None,
        }
    }

    /// Config for demo/unauthenticated mode: no JWT required, inject "demo-user" when no token present.
    pub fn demo() -> Self {
        Self {
            jwt_secret: None,
            issuer: None,
            jwks_url: None,
            jwks_file: None,
            jwks_cache_ttl: DEFAULT_JWKS_CACHE_TTL,
            passport_endpoints: Vec::new(),
            require_auth: false,
            max_token_age_hours: 24,
            revocation_check: None,
            use_clearinghouse: false,
            audience: None,
            external_mode: false,
            trusted_issuers: Vec::new(),
            visa_issuer: None,
            visa_jwks_url: None,
            denied_audit: None,
        }
    }

    /// Fail-closed: require a valid token; no demo-user injection.
    pub fn fail_closed() -> Self {
        Self {
            jwt_secret: None,
            issuer: None,
            jwks_url: None,
            jwks_file: None,
            jwks_cache_ttl: DEFAULT_JWKS_CACHE_TTL,
            passport_endpoints: Vec::new(),
            require_auth: true,
            max_token_age_hours: 24,
            revocation_check: None,
            use_clearinghouse: false,
            audience: None,
            external_mode: false,
            trusted_issuers: Vec::new(),
            visa_issuer: None,
            visa_jwks_url: None,
            denied_audit: None,
        }
    }

    /// Strict JWT validation from env (HelixTest `HELIXTEST_SHARED_SECRET` / `FERRUM_AUTH__JWT_SECRET`).
    pub fn from_env_strict() -> Option<Self> {
        let secret = std::env::var("FERRUM_AUTH__JWT_SECRET").ok()?;
        if secret.is_empty() {
            return None;
        }
        Some(Self {
            jwt_secret: Some(secret.into_bytes()),
            issuer: std::env::var("FERRUM_AUTH__ISSUER").ok(),
            jwks_url: std::env::var("FERRUM_AUTH__JWKS_URL").ok(),
            jwks_file: std::env::var("FERRUM_AUTH__JWKS_FILE").ok(),
            jwks_cache_ttl: DEFAULT_JWKS_CACHE_TTL,
            passport_endpoints: Vec::new(),
            require_auth: true,
            max_token_age_hours: 0,
            revocation_check: None,
            use_clearinghouse: false,
            audience: std::env::var("FERRUM_AUTH__AUDIENCE")
                .ok()
                .filter(|s| !s.is_empty()),
            external_mode: false,
            trusted_issuers: Vec::new(),
            visa_issuer: std::env::var("FERRUM_AUTH__VISA_ISSUER")
                .ok()
                .filter(|s| !s.is_empty()),
            visa_jwks_url: std::env::var("FERRUM_AUTH__VISA_JWKS_URL")
                .ok()
                .filter(|s| !s.is_empty()),
            denied_audit: None,
        })
    }
}

/// Extract Bearer token from Authorization header or from cookie (e.g. `ferrum_token`).
fn extract_token(request: &Request) -> Option<String> {
    let auth = request.headers().get("Authorization")?;
    let s = auth.to_str().ok()?;
    let prefix = "Bearer ";
    if let Some(stripped) = s.strip_prefix(prefix) {
        return Some(stripped.trim().to_string());
    }
    None
}

fn extract_token_from_cookie(request: &Request, cookie_name: &str) -> Option<String> {
    let cookie_header = request.headers().get("Cookie")?;
    let s = cookie_header.to_str().ok()?;
    for part in s.split(';') {
        let part = part.trim();
        let (name, value) = part.split_once('=')?;
        if name == cookie_name {
            return Some(value.to_string());
        }
    }
    None
}

/// Validate JWT and optionally GA4GH Passport; put [AuthClaims] in extensions.
/// Prefer [auth_middleware_with_config] when the caller can pass config directly (avoids relying on request extensions).
pub async fn auth_middleware(request: Request, next: Next) -> Response {
    let config = request
        .extensions()
        .get::<Arc<AuthMiddlewareConfig>>()
        .cloned();
    auth_middleware_with_config(config, request, next).await
}

fn unauthorized_json(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({
            "error": "unauthorized",
            "message": message,
        })),
    )
        .into_response()
}

/// Same as [auth_middleware] but takes config explicitly. Use this when the gateway passes config in so it is always available.
pub async fn auth_middleware_with_config(
    config: Option<Arc<AuthMiddlewareConfig>>,
    request: Request,
    next: Next,
) -> Response {
    let token =
        extract_token(&request).or_else(|| extract_token_from_cookie(&request, "ferrum_token"));

    let mut request = request;

    if let Some(token) = token {
        if let Some(ref cfg) = config {
            match decode_jwt_or_passport(&token, cfg).await {
                Ok(claims) => {
                    let revoked = if let (Some(jti), Some(check)) =
                        (claims.jti(), cfg.revocation_check.as_ref())
                    {
                        check.is_revoked(jti).await
                    } else {
                        false
                    };
                    if revoked {
                        if let Some(sink) = cfg.denied_audit.as_ref() {
                            Arc::clone(sink).record_spawn(
                                crate::DeniedReason::InvalidToken,
                                claims.sub().map(str::to_string),
                                None,
                                client_ip_hint(&request),
                            );
                        }
                        return unauthorized_json("token revoked");
                    }
                    request.extensions_mut().insert(claims);
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        jwks_url = ?cfg.jwks_url,
                        "JWT/Passport validation failed"
                    );
                    if let Some(sink) = cfg.denied_audit.as_ref() {
                        let reason =
                            if matches!(e.kind(), jsonwebtoken::errors::ErrorKind::InvalidAudience)
                            {
                                crate::DeniedReason::WrongAudience
                            } else {
                                crate::DeniedReason::InvalidToken
                            };
                        // Token did not validate: no trusted subject/audience to record.
                        Arc::clone(sink).record_spawn(reason, None, None, client_ip_hint(&request));
                    }
                    return unauthorized_json("invalid or expired token");
                }
            }
        } else {
            return unauthorized_json("authentication is not configured");
        }
    }

    // Demo mode: inject demo-user only when no token was sent and auth is not required.
    if request.extensions().get::<AuthClaims>().is_none() {
        let inject = config.as_ref().is_none_or(|cfg| !cfg.require_auth);
        if inject {
            let exp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64 + 86400 * 365)
                .unwrap_or(0);
            request.extensions_mut().insert(AuthClaims::Jwt {
                sub: "demo-user".to_string(),
                iss: Some("ferrum-demo".to_string()),
                exp,
                jti: None,
                scope: None,
                raw_token: None,
            });
        }
    }

    next.run(request).await
}

/// A07: Reject token if issued more than max_hours ago. 0 = skip check.
fn reject_token_if_too_old(
    iat: Option<i64>,
    max_hours: u32,
) -> Result<(), jsonwebtoken::errors::Error> {
    if max_hours == 0 {
        return Ok(());
    }
    let iat = iat.ok_or(jsonwebtoken::errors::ErrorKind::InvalidToken)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| jsonwebtoken::errors::ErrorKind::InvalidToken)?;
    let max_age_secs = u64::from(max_hours) * 3600;
    if now.as_secs().saturating_sub(iat as u64) > max_age_secs {
        return Err(jsonwebtoken::errors::ErrorKind::ExpiredSignature.into());
    }
    Ok(())
}

/// Decode as standard JWT (HS256) or as GA4GH Passport.
async fn decode_jwt_or_passport(
    token: &str,
    cfg: &AuthMiddlewareConfig,
) -> Result<AuthClaims, jsonwebtoken::errors::Error> {
    #[cfg(feature = "clearinghouse")]
    if cfg.use_clearinghouse {
        if let Ok(claims) = decode_passport_via_clearinghouse(token, cfg).await {
            reject_token_if_too_old(claims.iat(), cfg.max_token_age_hours)?;
            return Ok(claims);
        }
    }

    // Try as GA4GH Passport (has ga4gh_passport_v1 claim)
    if let Ok(claims) = decode_passport_jwt(token, cfg).await {
        reject_token_if_too_old(claims.iat, cfg.max_token_age_hours)?;
        let claim_present = claims.ga4gh_passport_v1.is_some();
        let mut visa_jwts = claims.ga4gh_passport_v1.clone().unwrap_or_default();
        // ADR-034: Visas not embedded → UserInfo from configured issuer only, fail closed.
        // ADR-036/037: an embedded empty list → UserInfo. 401/403 rejects the token;
        // UserInfo unreachable → identity only.
        if visa_jwts.is_empty() && cfg.external_mode {
            let issuer = issuer_to_ask(cfg, claims.iss.as_deref())?;
            let exp = claims.exp.unwrap_or(0);
            visa_jwts = if claim_present {
                crate::userinfo_visas::visas_for_empty_embedded_list(&issuer, token, exp).await?
            } else {
                crate::userinfo_visas::visas_from_userinfo(&issuer, token, exp).await?
            };
        }
        let visas = if cfg.use_clearinghouse {
            decode_passport_visas_clearinghouse(token, &visa_jwts).await
        } else {
            decode_passport_visas_verified(&visa_jwts, cfg).await
        };
        let mut claims = claims.clone();
        claims.ga4gh_passport_v1 = Some(visa_jwts);
        return Ok(AuthClaims::Passport {
            claims,
            visas,
            raw_token: Some(token.to_string()),
        });
    }

    // Try as standard JWT — OWASP A02: algorithm pinning, never accept none or HS256 when RS256 expected
    if let Some(ref secret) = cfg.jwt_secret {
        let key = DecodingKey::from_secret(secret)?;
        let mut validation = Validation::new(Algorithm::HS256);
        validation.algorithms = vec![Algorithm::HS256];
        validation.validate_exp = true;
        // HS256 is a shared secret, so a second issuer only means a second name on the
        // same key; it is accepted here for symmetry with the JWKS path.
        let issuers = accepted_issuers(cfg);
        if !issuers.is_empty() {
            validation.iss = Some(issuers.iter().cloned().collect::<HashSet<_>>());
        }
        apply_audience(&mut validation, cfg);
        let data = decode::<PassportClaims>(token, &key, &validation)?;
        reject_token_if_too_old(data.claims.iat, cfg.max_token_age_hours)?;
        if let Some(ref scope) = data.claims.scope {
            if scope
                .split(|c: char| c.is_whitespace() || c == ',')
                .any(|s| {
                    matches!(
                        s,
                        VISA_COLLECTOR | VISA_ANALYST | VISA_SYNC_OPERATOR | VISA_ADMIN
                    )
                })
            {
                return Ok(scope_to_passport_claims(&data.claims, token));
            }
        }
        return Ok(AuthClaims::Jwt {
            sub: data.claims.sub.unwrap_or_default(),
            iss: data.claims.iss,
            exp: data.claims.exp.unwrap_or(0),
            jti: data.claims.jti,
            scope: data.claims.scope,
            raw_token: Some(token.to_string()),
        });
    }

    Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into())
}

struct CachedJwks {
    fetched_at: Instant,
    set: jsonwebtoken::jwk::JwkSet,
}

static JWKS_CACHE: LazyLock<Mutex<HashMap<String, CachedJwks>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn resolve_jwks_path(jwks_file: &str) -> std::path::PathBuf {
    jwks_file
        .strip_prefix("file://")
        .unwrap_or(jwks_file)
        .into()
}

fn load_jwks_from_file(
    path: &std::path::Path,
) -> Result<jsonwebtoken::jwk::JwkSet, jsonwebtoken::errors::Error> {
    let raw =
        std::fs::read_to_string(path).map_err(|_| jsonwebtoken::errors::ErrorKind::InvalidToken)?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|_| jsonwebtoken::errors::ErrorKind::InvalidToken)?;
    serde_json::from_value(value).map_err(|_| jsonwebtoken::errors::ErrorKind::InvalidToken.into())
}

fn jwks_cache_key(cfg: &AuthMiddlewareConfig) -> String {
    if let Some(file) = cfg.jwks_file.as_deref().filter(|s| !s.is_empty()) {
        return file.to_string();
    }
    if let Some(url) = cfg.jwks_url.as_deref().filter(|s| !s.is_empty()) {
        return url.to_string();
    }
    if cfg.external_mode {
        if let Some(issuer) = cfg.issuer.as_deref().filter(|s| !s.is_empty()) {
            return format!("oidc:{}", issuer.trim_end_matches('/'));
        }
    }
    String::new()
}

fn can_discover_jwks(cfg: &AuthMiddlewareConfig) -> bool {
    cfg.external_mode
        && cfg
            .issuer
            .as_deref()
            .is_some_and(|issuer| !issuer.is_empty())
        && cfg.jwks_url.as_deref().map(str::is_empty).unwrap_or(true)
        && cfg.jwks_file.as_deref().map(str::is_empty).unwrap_or(true)
}

fn issuer_and_jwks_share_scheme(issuer: &str, jwks_uri: &str) -> bool {
    let issuer_scheme = issuer.split("://").next();
    let jwks_scheme = jwks_uri.split("://").next();
    matches!(
        (issuer_scheme, jwks_scheme),
        (Some("https"), Some("https")) | (Some("http"), Some("http"))
    )
}

async fn discover_jwks_uri(issuer: &str) -> Result<String, jsonwebtoken::errors::Error> {
    let issuer = issuer.trim_end_matches('/');
    let url = format!("{issuer}/.well-known/openid-configuration");
    let client = reqwest::Client::new();
    let response = client
        .get(&url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|err| {
            tracing::warn!(issuer, error = %err, "OIDC discovery failed");
            jsonwebtoken::errors::ErrorKind::InvalidToken
        })?;
    if !response.status().is_success() {
        tracing::warn!(issuer, status = %response.status(), "OIDC discovery failed");
        return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
    }
    let document: serde_json::Value = response.json().await.map_err(|err| {
        tracing::warn!(issuer, error = %err, "OIDC discovery document was not JSON");
        jsonwebtoken::errors::ErrorKind::InvalidToken
    })?;
    let document_issuer = document
        .get("issuer")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim_end_matches('/');
    if document_issuer != issuer {
        tracing::warn!(
            configured = issuer,
            document = document_issuer,
            "OIDC discovery issuer does not match the configured issuer"
        );
        return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
    }
    let Some(jwks_uri) = document
        .get("jwks_uri")
        .and_then(|value| value.as_str())
        .filter(|uri| !uri.is_empty())
    else {
        tracing::warn!(issuer, "OIDC discovery document has no jwks_uri");
        return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
    };
    if !issuer_and_jwks_share_scheme(issuer, jwks_uri) {
        tracing::warn!(
            issuer,
            jwks_uri,
            "JWKS URI scheme does not match the issuer"
        );
        return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
    }
    Ok(jwks_uri.to_string())
}

async fn resolve_jwks_url(
    cfg: &AuthMiddlewareConfig,
) -> Result<String, jsonwebtoken::errors::Error> {
    if let Some(url) = cfg.jwks_url.clone().filter(|url| !url.is_empty()) {
        return Ok(url);
    }
    if cfg.external_mode {
        let issuer = cfg
            .issuer
            .as_deref()
            .filter(|issuer| !issuer.is_empty())
            .ok_or(jsonwebtoken::errors::ErrorKind::InvalidToken)?;
        return discover_jwks_uri(issuer).await;
    }
    Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into())
}

async fn fetch_jwks_cached(
    cfg: &AuthMiddlewareConfig,
    force_refresh: bool,
) -> Result<jsonwebtoken::jwk::JwkSet, jsonwebtoken::errors::Error> {
    let cache_key = jwks_cache_key(cfg);
    if cache_key.is_empty() {
        return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
    }

    if force_refresh {
        if let Ok(mut cache) = JWKS_CACHE.lock() {
            cache.remove(&cache_key);
        }
    } else if let Ok(cache) = JWKS_CACHE.lock() {
        if let Some(entry) = cache.get(&cache_key) {
            if entry.fetched_at.elapsed() < cfg.jwks_cache_ttl {
                return Ok(entry.set.clone());
            }
        }
    }

    let set = if let Some(ref file) = cfg.jwks_file {
        load_jwks_from_file(&resolve_jwks_path(file))?
    } else {
        let jwks_url = resolve_jwks_url(cfg).await?;
        let client = reqwest::Client::new();
        let mut last_err = None;
        let mut jwks_value = None;
        for attempt in 0..3 {
            match client
                .get(&jwks_url)
                .timeout(Duration::from_secs(15))
                .send()
                .await
            {
                Ok(resp) => match resp.json::<serde_json::Value>().await {
                    Ok(value) => {
                        jwks_value = Some(value);
                        break;
                    }
                    Err(e) => last_err = Some(format!("JWKS JSON decode: {e}")),
                },
                Err(e) => {
                    last_err = Some(e.to_string());
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(500 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        let jwks_value = jwks_value.ok_or_else(|| {
            tracing::warn!(
                jwks_url = %jwks_url,
                error = last_err.as_deref().unwrap_or("unknown"),
                "JWKS fetch failed after retries"
            );
            jsonwebtoken::errors::ErrorKind::InvalidToken
        })?;
        serde_json::from_value(jwks_value)
            .map_err(|_| jsonwebtoken::errors::ErrorKind::InvalidToken)?
    };

    if let Ok(mut cache) = JWKS_CACHE.lock() {
        cache.insert(
            cache_key,
            CachedJwks {
                fetched_at: Instant::now(),
                set: set.clone(),
            },
        );
    }

    Ok(set)
}

/// Pre-fetch JWKS at gateway startup so the first authenticated request avoids cold-start latency.
pub async fn warm_jwks_cache(cfg: &AuthMiddlewareConfig) {
    if cfg.jwks_url.is_none() && cfg.jwks_file.is_none() && !can_discover_jwks(cfg) {
        return;
    }
    match fetch_jwks_cached(cfg, false).await {
        Ok(set) => tracing::info!(
            keys = set.keys.len(),
            jwks_url = ?cfg.jwks_url,
            "JWKS cache warmed"
        ),
        Err(e) => tracing::warn!(
            error = %e,
            jwks_url = ?cfg.jwks_url,
            "JWKS cache warm failed"
        ),
    }
}

fn peek_jwt_claim_string(token: &str, claim: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let payload_bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&payload_bytes).ok()?;
    value
        .get(claim)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

#[cfg(feature = "clearinghouse")]
fn peek_jwt_claim_string_array(token: &str, claim: &str) -> Option<Vec<String>> {
    let payload = token.split('.').nth(1)?;
    let payload_bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&payload_bytes).ok()?;
    let arr = value.get(claim)?.as_array()?;
    let out: Vec<String> = arr
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Every `iss` this node accepts: the configured issuer and the trusted issuers of N2,
/// each without a trailing slash. Empty = accept any issuer, which is the behaviour of a
/// node with no issuer configured and is left as it was.
fn accepted_issuers(cfg: &AuthMiddlewareConfig) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(iss) = cfg.issuer.as_deref().filter(|s| !s.is_empty()) {
        out.push(iss.trim_end_matches('/').to_string());
    }
    for extra in &cfg.trusted_issuers {
        let iss = extra.normalized_issuer();
        if !iss.is_empty() && !out.contains(&iss) {
            out.push(iss);
        }
    }
    out
}

/// The broker whose UserInfo is asked for the visas of a token that carries none: the one that
/// made the token. A token of a trusted second broker (N2) is unknown to the first, which would
/// refuse it, and should not be shown it. The answer is always an address of the configuration,
/// never one that only the token names.
fn issuer_to_ask(
    cfg: &AuthMiddlewareConfig,
    token_iss: Option<&str>,
) -> Result<String, jsonwebtoken::errors::Error> {
    let accepted = accepted_issuers(cfg);
    let iss = token_iss.unwrap_or("").trim_end_matches('/');
    accepted
        .iter()
        .find(|known| *known == iss)
        .or_else(|| accepted.first())
        .cloned()
        .ok_or(jsonwebtoken::errors::ErrorKind::InvalidToken.into())
}

fn apply_audience(validation: &mut Validation, cfg: &AuthMiddlewareConfig) {
    if let Some(ref aud) = cfg.audience {
        validation.set_audience(&[aud.as_str()]);
        validation.validate_aud = true;
    } else {
        validation.validate_aud = false;
    }
}

fn passport_decode_validation(alg: Algorithm, cfg: &AuthMiddlewareConfig) -> Validation {
    let mut validation = Validation::new(alg);
    validation.validate_exp = true;
    // Exactly the header's algorithm (already limited to RS256/ES256 above): jsonwebtoken 12
    // refuses a list that holds an algorithm of another key family than the JWK.
    validation.algorithms = vec![alg];
    let issuers = accepted_issuers(cfg);
    if !issuers.is_empty() {
        validation.set_issuer(&issuers);
    }
    apply_audience(&mut validation, cfg);
    validation
}

fn map_passport_decode_error(
    err: jsonwebtoken::errors::Error,
    token: &str,
    cfg: &AuthMiddlewareConfig,
    kid: &str,
    stage: &str,
) -> jsonwebtoken::errors::Error {
    tracing::warn!(
        stage = stage,
        kind = ?err.kind(),
        error = %err,
        kid = %kid,
        token_iss = peek_jwt_claim_string(token, "iss").as_deref().unwrap_or(""),
        configured_iss = cfg.issuer.as_deref().unwrap_or(""),
        jwks_url = ?cfg.jwks_url,
        "Passport JWT decode failed"
    );
    err
}

#[cfg(feature = "clearinghouse")]
static CLEARINGHOUSE_CACHE: LazyLock<
    Mutex<HashMap<String, Arc<ga4gh_clearinghouse::Clearinghouse>>>,
> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[cfg(feature = "clearinghouse")]
async fn clearinghouse_for_cfg(
    cfg: &AuthMiddlewareConfig,
) -> Result<Arc<ga4gh_clearinghouse::Clearinghouse>, jsonwebtoken::errors::Error> {
    use ga4gh_clearinghouse::{Clearinghouse, ClearinghouseConfig, TrustedBroker};

    let issuer = cfg
        .issuer
        .clone()
        .or_else(|| std::env::var("FERRUM_AUTH__ISSUER").ok())
        .filter(|s| !s.is_empty())
        .ok_or(jsonwebtoken::errors::ErrorKind::InvalidToken)?;
    let jwks_url = cfg
        .jwks_url
        .clone()
        .or_else(|| std::env::var("FERRUM_AUTH__JWKS_URL").ok())
        .filter(|s| !s.is_empty());
    let jwks_url = if let Some(url) = jwks_url {
        url
    } else if cfg.external_mode {
        discover_jwks_uri(&issuer).await?
    } else {
        return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
    };
    if !jwks_url.starts_with("http://") && !jwks_url.starts_with("https://") {
        return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
    }

    let visa_issuer = cfg
        .visa_issuer
        .as_deref()
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());
    let visa_jwks = cfg.visa_jwks_url.clone().filter(|s| !s.is_empty());
    let cache_key = format!(
        "{}|{}|{}|{}",
        issuer.trim_end_matches('/'),
        jwks_url,
        visa_issuer.as_deref().unwrap_or(""),
        visa_jwks.as_deref().unwrap_or("")
    );
    if let Ok(cache) = CLEARINGHOUSE_CACHE.lock() {
        if let Some(existing) = cache.get(&cache_key) {
            return Ok(Arc::clone(existing));
        }
    }

    let mut brokers = vec![TrustedBroker::new(
        issuer.trim_end_matches('/').to_string(),
        jwks_url,
    )];
    if let (Some(viss), Some(vjwks)) = (visa_issuer, visa_jwks) {
        if (vjwks.starts_with("http://") || vjwks.starts_with("https://"))
            && viss != issuer.trim_end_matches('/')
        {
            brokers.push(TrustedBroker::new(viss, vjwks));
        }
    }
    // N2: a Passport from another node's broker is verified against that broker's own keys.
    for extra in &cfg.trusted_issuers {
        let iss = extra.normalized_issuer();
        if iss != issuer.trim_end_matches('/') && !brokers.iter().any(|b| b.issuer == iss) {
            brokers.push(TrustedBroker::new(iss, extra.jwks_url.trim().to_string()));
        }
    }

    let clearinghouse = Clearinghouse::new(ClearinghouseConfig::new(brokers, cfg.jwks_cache_ttl))
        .await
        .map_err(|err| {
            tracing::warn!(error = %err, "failed to initialize ga4gh-clearinghouse");
            jsonwebtoken::errors::ErrorKind::InvalidToken
        })?;
    let clearinghouse = Arc::new(clearinghouse);
    if let Ok(mut cache) = CLEARINGHOUSE_CACHE.lock() {
        cache.insert(cache_key, Arc::clone(&clearinghouse));
    }
    Ok(clearinghouse)
}

#[cfg(feature = "clearinghouse")]
async fn decode_passport_via_clearinghouse(
    token: &str,
    cfg: &AuthMiddlewareConfig,
) -> Result<AuthClaims, jsonwebtoken::errors::Error> {
    let clearinghouse = clearinghouse_for_cfg(cfg).await?;
    let mut passport = clearinghouse
        .validate_passport(token)
        .await
        .map_err(|err| {
            tracing::warn!(
                error = %err,
                token_iss = peek_jwt_claim_string(token, "iss").as_deref().unwrap_or(""),
                configured_iss = cfg.issuer.as_deref().unwrap_or(""),
                jwks_url = ?cfg.jwks_url,
                "clearinghouse passport validation failed"
            );
            jsonwebtoken::errors::ErrorKind::InvalidToken
        })?;
    // ADR-034: Visas not embedded → UserInfo from configured issuer discovery only, fail
    // closed. ADR-036/037: an embedded empty list → UserInfo; 401/403 rejects the token,
    // UserInfo unreachable → identity only.
    // The signature was verified above, so reading the payload for the claim is safe.
    if passport.visa_jwts.is_empty() && cfg.external_mode {
        let issuer = issuer_to_ask(cfg, Some(&passport.iss))?;
        passport.visa_jwts = if crate::userinfo_visas::passport_claim_present(token) {
            crate::userinfo_visas::visas_for_empty_embedded_list(&issuer, token, passport.exp)
                .await?
        } else {
            crate::userinfo_visas::visas_from_userinfo(&issuer, token, passport.exp).await?
        };
    }
    // No Visa JWTs: nothing to verify. The clearinghouse would ask UserInfo again.
    let visa_objects = if passport.visa_jwts.is_empty() {
        Vec::new()
    } else {
        match clearinghouse.extract_visas(&passport, token).await {
            Ok(visas) => visas
                .into_iter()
                .map(|visa| VisaObject {
                    r#type: visa.claim.r#type.to_string(),
                    asserted: visa.claim.asserted,
                    value: visa.claim.value,
                    source: visa.claim.source,
                    conditions: visa
                        .claim
                        .conditions
                        .as_ref()
                        .and_then(|c| serde_json::to_value(c).ok())
                        .map(|v| vec![v]),
                    by: visa
                        .claim
                        .by
                        .as_ref()
                        .and_then(|b| serde_json::to_value(b).ok())
                        .and_then(|v| v.as_str().map(str::to_string)),
                })
                .collect(),
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    embedded_visa_count = passport.visa_jwts.len(),
                    "clearinghouse visa extract failed; refusing unverified embedded visas"
                );
                Vec::new()
            }
        }
    };
    Ok(AuthClaims::Passport {
        claims: PassportClaims {
            sub: Some(passport.sub),
            iss: Some(passport.iss),
            exp: Some(passport.exp),
            iat: Some(passport.iat),
            jti: Some(passport.jti),
            ga4gh_passport_v1: Some(passport.visa_jwts),
            scope: passport.scope,
            aud: passport.aud,
            // Broker-verified AffiliationAndRole flatten; survives when Visa JWTs
            // are issued by a separate Visa Registry (iss ≠ broker TrustedBroker).
            groups: peek_jwt_claim_string_array(token, "groups"),
        },
        visas: visa_objects,
        raw_token: Some(token.to_string()),
    })
}

fn scope_to_passport_claims(claims: &PassportClaims, token: &str) -> AuthClaims {
    let visas = claims
        .scope
        .as_deref()
        .unwrap_or("")
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| s.starts_with("ferrum:"))
        .map(|value| VisaObject {
            r#type: "AffiliationAndRole".to_string(),
            asserted: claims.iat.unwrap_or(0),
            value: value.to_string(),
            source: claims
                .iss
                .clone()
                .unwrap_or_else(|| "ferrum-edge-local".into()),
            conditions: None,
            by: claims.sub.clone(),
        })
        .collect();
    AuthClaims::Passport {
        claims: claims.clone(),
        visas,
        raw_token: Some(token.to_string()),
    }
}

async fn decode_passport_jwt(
    token: &str,
    cfg: &AuthMiddlewareConfig,
) -> Result<PassportClaims, jsonwebtoken::errors::Error> {
    let decoded_header = jsonwebtoken::decode_header(token)?;

    // OWASP A02: pin to RS256/ES256 for Passport; never HS256 or None.
    let alg = decoded_header.alg;
    if alg != Algorithm::RS256 && alg != Algorithm::ES256 {
        return Err(jsonwebtoken::errors::ErrorKind::InvalidAlgorithm.into());
    }

    if cfg.jwks_url.is_none() && cfg.jwks_file.is_none() && !can_discover_jwks(cfg) {
        return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
    }

    let kid = decoded_header.kid.unwrap_or_default();
    let validation = passport_decode_validation(alg, cfg);

    for attempt in 0..2 {
        let force_refresh = attempt > 0;
        let set = fetch_jwks_cached(cfg, force_refresh).await?;
        let jwk = if !kid.is_empty() {
            set.find(&kid)
        } else {
            set.keys.first()
        };
        let Some(jwk) = jwk else {
            if force_refresh || cfg.jwks_file.is_some() {
                return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
            }
            continue;
        };

        let key = match jsonwebtoken::DecodingKey::from_jwk(jwk) {
            Ok(key) => key,
            Err(err) => {
                return Err(map_passport_decode_error(
                    err,
                    token,
                    cfg,
                    &kid,
                    "decoding_key_from_jwk",
                ));
            }
        };

        match jsonwebtoken::decode::<PassportClaims>(token, &key, &validation) {
            Ok(data) => return Ok(data.claims),
            Err(err) if attempt == 0 && should_refresh_jwks_after_decode(&err, cfg) => {
                tracing::info!(
                    kind = ?err.kind(),
                    kid = %kid,
                    jwks_url = ?cfg.jwks_url,
                    "Passport JWT verify failed; refreshing JWKS and retrying"
                );
            }
            Err(err) => {
                return Err(map_passport_decode_error(err, token, cfg, &kid, "decode"));
            }
        }
    }

    Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into())
}

fn should_refresh_jwks_after_decode(
    err: &jsonwebtoken::errors::Error,
    cfg: &AuthMiddlewareConfig,
) -> bool {
    if cfg.jwks_file.is_some() {
        return false;
    }
    matches!(
        err.kind(),
        jsonwebtoken::errors::ErrorKind::InvalidSignature
            | jsonwebtoken::errors::ErrorKind::InvalidKeyFormat
    )
}

async fn decode_passport_visas_clearinghouse(
    passport_jwt: &str,
    visa_jwts: &[String],
) -> Vec<VisaObject> {
    #[cfg(feature = "clearinghouse")]
    {
        let _ = visa_jwts;
        use std::time::Duration;

        use ga4gh_clearinghouse::{Clearinghouse, ClearinghouseConfig, TrustedBroker};

        let jwks_url = std::env::var("FERRUM_AUTH__JWKS_URL").ok();
        let issuer = std::env::var("FERRUM_AUTH__ISSUER").ok();

        let mut trusted = match (issuer, jwks_url) {
            (Some(iss), Some(jwks)) if !iss.is_empty() && !jwks.is_empty() => {
                vec![TrustedBroker::new(iss, jwks)]
            }
            _ => Vec::new(),
        };
        if let (Ok(viss), Ok(vjwks)) = (
            std::env::var("FERRUM_AUTH__VISA_ISSUER"),
            std::env::var("FERRUM_AUTH__VISA_JWKS_URL"),
        ) {
            let viss = viss.trim_end_matches('/').to_string();
            if !viss.is_empty()
                && !vjwks.is_empty()
                && (vjwks.starts_with("http://") || vjwks.starts_with("https://"))
            {
                trusted.push(TrustedBroker::new(viss, vjwks));
            }
        }
        // N2: the same list the middleware trusts, so a visa from another node's broker is
        // verified here too instead of being dropped as unverifiable.
        if let Ok(raw) = std::env::var("FERRUM_AUTH__TRUSTED_ISSUERS") {
            for extra in crate::config::parse_trusted_issuers(&raw) {
                let iss = extra.normalized_issuer();
                if !trusted.iter().any(|b| b.issuer == iss) {
                    trusted.push(TrustedBroker::new(iss, extra.jwks_url.trim().to_string()));
                }
            }
        }

        if trusted.is_empty() {
            tracing::warn!(
                "clearinghouse enabled but FERRUM_AUTH__ISSUER/JWKS_URL missing; refusing unverified visas"
            );
            return Vec::new();
        }

        let result = async {
            let clearinghouse =
                Clearinghouse::new(ClearinghouseConfig::new(trusted, Duration::from_secs(300)))
                    .await
                    .map_err(|_| jsonwebtoken::errors::ErrorKind::InvalidToken)?;

            let passport = clearinghouse
                .validate_passport(passport_jwt)
                .await
                .map_err(|_| jsonwebtoken::errors::ErrorKind::InvalidToken)?;
            clearinghouse
                .extract_visas(&passport, passport_jwt)
                .await
                .map_err(|_| jsonwebtoken::errors::ErrorKind::InvalidToken)
        }
        .await;

        match result {
            Ok(visas) => visas
                .into_iter()
                .map(|visa| VisaObject {
                    r#type: visa.claim.r#type.to_string(),
                    asserted: visa.claim.asserted,
                    value: visa.claim.value,
                    source: visa.claim.source,
                    conditions: visa
                        .claim
                        .conditions
                        .as_ref()
                        .and_then(|c| serde_json::to_value(c).ok())
                        .map(|v| vec![v]),
                    by: visa
                        .claim
                        .by
                        .as_ref()
                        .and_then(|b| serde_json::to_value(b).ok())
                        .and_then(|v| v.as_str().map(str::to_string)),
                })
                .collect(),
            Err(_) => {
                tracing::warn!("clearinghouse visa extract failed; refusing unverified visas");
                Vec::new()
            }
        }
    }

    #[cfg(not(feature = "clearinghouse"))]
    {
        let _ = passport_jwt;
        let _ = visa_jwts;
        tracing::warn!(
            "clearinghouse requested but crate built without the feature; refusing unverified visas"
        );
        Vec::new()
    }
}

async fn decode_passport_visas_verified(
    visa_jwts: &[String],
    cfg: &AuthMiddlewareConfig,
) -> Vec<VisaObject> {
    let mut out = Vec::new();
    for token in visa_jwts {
        match verify_visa_jwt(token, cfg).await {
            Ok(Some(v)) => out.push(v),
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(error = %e, "dropping visa JWT that failed signature verification");
            }
        }
    }
    out
}

async fn verify_visa_jwt(
    token: &str,
    cfg: &AuthMiddlewareConfig,
) -> Result<Option<VisaObject>, jsonwebtoken::errors::Error> {
    let header = jsonwebtoken::decode_header(token)?;
    let alg = header.alg;
    if alg == Algorithm::HS256 {
        let secret = cfg
            .jwt_secret
            .as_deref()
            .ok_or(jsonwebtoken::errors::ErrorKind::InvalidAlgorithm)?;
        let mut validation = Validation::new(Algorithm::HS256);
        validation.algorithms = vec![Algorithm::HS256];
        validation.validate_exp = true;
        let data =
            decode::<VisaJwtPayload>(token, &DecodingKey::from_secret(secret)?, &validation)?;
        return Ok(data.claims.ga4gh_visa_v1);
    }
    if alg != Algorithm::RS256 && alg != Algorithm::ES256 {
        return Err(jsonwebtoken::errors::ErrorKind::InvalidAlgorithm.into());
    }
    if cfg.jwks_url.is_none() && cfg.jwks_file.is_none() && !can_discover_jwks(cfg) {
        return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
    }
    let kid = header.kid.unwrap_or_default();
    // Visa issuer is often not the Passport broker; do not pin `iss` to cfg.issuer.
    let mut validation = Validation::new(alg);
    validation.validate_exp = true;
    validation.validate_aud = false;
    // Exactly the header's algorithm (already limited to RS256/ES256 above): jsonwebtoken 12
    // refuses a list that holds an algorithm of another key family than the JWK.
    validation.algorithms = vec![alg];

    for attempt in 0..2 {
        let set = fetch_jwks_cached(cfg, attempt > 0).await?;
        let jwk = if !kid.is_empty() {
            set.find(&kid)
        } else {
            set.keys.first()
        };
        let Some(jwk) = jwk else {
            continue;
        };
        let key = DecodingKey::from_jwk(jwk)?;
        match decode::<VisaJwtPayload>(token, &key, &validation) {
            Ok(data) => return Ok(data.claims.ga4gh_visa_v1),
            Err(e) if attempt == 0 && should_refresh_jwks_after_decode(&e, cfg) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into())
}

#[derive(Debug, Deserialize)]
struct VisaJwtPayload {
    #[serde(rename = "ga4gh_visa_v1")]
    ga4gh_visa_v1: Option<VisaObject>,
}

/// Tower-compatible auth layer.
pub fn auth_layer(config: Option<Arc<AuthMiddlewareConfig>>) -> impl Clone {
    axum::middleware::from_fn::<_, axum::body::Body>(move |req: Request, next: Next| {
        let config = config.clone();
        Box::pin(async move {
            let mut req = req;
            if let Some(cfg) = config {
                req.extensions_mut().insert(cfg);
            }
            auth_middleware(req, next).await
        })
    })
}

#[cfg(test)]
mod rs256_oidc_tests {
    //! An ordinary OIDC access token (RS256, JWKS, `iss`, `aud`) must pass the
    //! built-in check. jsonwebtoken 12 refused it while the allowed list also held
    //! ES256 (another key family), so every such token got 401 (since v0.3.26).
    use super::{decode_jwt_or_passport, AuthClaims, AuthMiddlewareConfig};
    use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};

    /// Test-only key (tests/fixtures, allowlisted in .gitleaks.toml).
    const KEY: &str = include_str!("../tests/fixtures/test-rs256.key.pem");
    const JWKS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/test-rs256.jwks.json"
    );

    fn cfg() -> AuthMiddlewareConfig {
        AuthMiddlewareConfig::from_crate_config(&crate::config::AuthConfig {
            issuer: Some("https://idp.test".into()),
            jwks_file: Some(JWKS.into()),
            audience: Some("bra".into()),
            max_token_age_hours: 24,
            ..Default::default()
        })
    }

    fn token(aud: &str) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some("test-rs256".into());
        let claims = serde_json::json!({
            "sub": "alice", "iss": "https://idp.test", "aud": aud,
            "iat": now, "exp": now + 600, "groups": ["lab-a"],
        });
        encode(
            &header,
            &claims,
            &EncodingKey::from_rsa_pem(KEY.as_bytes()).unwrap(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn rs256_oidc_token_is_accepted() {
        let t = token("bra");
        let claims = decode_jwt_or_passport(&t, &cfg())
            .await
            .expect("RS256 OIDC token must verify");
        assert_eq!(claims.sub(), Some("alice"));
        assert!(matches!(claims, AuthClaims::Passport { .. }));
        assert_eq!(claims.raw_token(), Some(t.as_str()));
    }

    #[tokio::test]
    async fn rs256_token_for_another_audience_is_refused() {
        assert!(decode_jwt_or_passport(&token("other"), &cfg())
            .await
            .is_err());
    }
}

#[cfg(test)]
mod jwt_secret_tests {
    use super::AuthMiddlewareConfig;

    #[test]
    fn empty_jwt_secret_turns_hs256_off() {
        for secret in ["", "   "] {
            let cfg = crate::config::AuthConfig {
                jwt_secret: Some(secret.into()),
                ..Default::default()
            };
            assert!(
                AuthMiddlewareConfig::from_crate_config(&cfg)
                    .jwt_secret
                    .is_none(),
                "{secret:?}"
            );
        }
        let cfg = crate::config::AuthConfig {
            jwt_secret: Some("a-real-secret-of-sufficient-length".into()),
            ..Default::default()
        };
        assert!(AuthMiddlewareConfig::from_crate_config(&cfg)
            .jwt_secret
            .is_some());
    }
}

#[cfg(test)]
mod published_access_tests {
    use super::{AuthClaims, PassportClaims, VisaObject};

    fn passport_with_grant(value: &str) -> AuthClaims {
        AuthClaims::Passport {
            claims: PassportClaims {
                sub: Some("researcher@example.org".to_string()),
                iss: None,
                exp: None,
                iat: None,
                jti: None,
                ga4gh_passport_v1: None,
                scope: None,
                aud: None,
                groups: None,
            },
            visas: vec![VisaObject {
                r#type: "ControlledAccessGrants".to_string(),
                asserted: 0,
                value: value.to_string(),
                source: "ads".to_string(),
                conditions: None,
                by: None,
            }],
            raw_token: None,
        }
    }

    #[test]
    fn published_access_matches_ads_uuid_or_drs_scope() {
        let ads_id = "550e8400-e29b-41d4-a716-446655440000";
        let object_id = "obj-abc";
        let by_uuid = passport_with_grant(ads_id);
        assert!(by_uuid.has_published_dataset_access(ads_id, object_id));

        let by_drs = passport_with_grant("drs:obj-abc");
        assert!(by_drs.has_published_dataset_access(ads_id, object_id));

        let no_grant = passport_with_grant("other-dataset");
        assert!(!no_grant.has_published_dataset_access(ads_id, object_id));
    }

    #[test]
    fn collector_scope_allows_ingest() {
        let claims = AuthClaims::Jwt {
            sub: "alice".into(),
            iss: Some("ferrum-edge-local".into()),
            exp: 0,
            jti: None,
            scope: Some("ferrum:collector".into()),
            raw_token: None,
        };
        assert!(claims.can_ingest());
        assert!(!claims.can_sync());
    }

    #[test]
    fn require_auth_enabled_reads_env() {
        let prev = std::env::var("FERRUM_AUTH__REQUIRE_AUTH").ok();
        let prev_runtime = super::REQUIRE_AUTH_RUNTIME.load(std::sync::atomic::Ordering::Relaxed);
        std::env::remove_var("FERRUM_AUTH__REQUIRE_AUTH");
        super::set_require_auth_runtime(true);
        assert!(super::require_auth_enabled());
        std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "true");
        assert!(super::require_auth_enabled());
        std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "1");
        assert!(super::require_auth_enabled());
        std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", "false");
        assert!(!super::require_auth_enabled());
        assert!(!super::require_auth_from_env_or(true));
        std::env::remove_var("FERRUM_AUTH__REQUIRE_AUTH");
        assert!(super::require_auth_from_env_or(true));
        assert!(!super::require_auth_from_env_or(false));
        super::set_require_auth_runtime(prev_runtime);
        match prev {
            Some(v) => std::env::set_var("FERRUM_AUTH__REQUIRE_AUTH", v),
            None => std::env::remove_var("FERRUM_AUTH__REQUIRE_AUTH"),
        }
    }

    #[test]
    fn admin_visa_is_exact_match_not_substring() {
        let claims = passport_with_grant("prefix-ferrum:admin-suffix");
        assert!(!claims.is_admin());
        let admin = AuthClaims::Passport {
            claims: PassportClaims {
                sub: Some("admin@example.org".to_string()),
                iss: None,
                exp: None,
                iat: None,
                jti: None,
                ga4gh_passport_v1: None,
                scope: None,
                aud: None,
                groups: None,
            },
            visas: vec![VisaObject {
                r#type: "AffiliationAndRole".to_string(),
                asserted: 0,
                value: super::VISA_ADMIN.to_string(),
                source: "test".to_string(),
                conditions: None,
                by: None,
            }],
            raw_token: None,
        };
        assert!(admin.is_admin());
    }

    #[test]
    fn cookie_name_is_exact_not_prefix() {
        use axum::http::Request;
        let req = Request::builder()
            .header("Cookie", "ferrum_token_evil=bad; ferrum_token=good")
            .body(axum::body::Body::empty())
            .unwrap();
        assert_eq!(
            super::extract_token_from_cookie(&req, "ferrum_token").as_deref(),
            Some("good")
        );
        let prefix_only = Request::builder()
            .header("Cookie", "ferrum_token_evil=bad")
            .body(axum::body::Body::empty())
            .unwrap();
        assert_eq!(
            super::extract_token_from_cookie(&prefix_only, "ferrum_token"),
            None
        );
    }

    #[test]
    fn sync_operator_scope_allows_sync() {
        let claims = AuthClaims::Jwt {
            sub: "bob".into(),
            iss: None,
            exp: 0,
            jti: None,
            scope: Some("ferrum:sync_operator".into()),
            raw_token: None,
        };
        assert!(claims.can_sync());
    }

    #[test]
    fn broker_groups_allow_analyze_without_visa_objects() {
        let claims = AuthClaims::Passport {
            claims: PassportClaims {
                sub: Some("researcher".into()),
                iss: Some("https://broker.example".into()),
                exp: Some(9_999_999_999),
                iat: Some(1),
                jti: None,
                ga4gh_passport_v1: Some(vec![]),
                scope: Some("openid ga4gh_passport_v1".into()),
                aud: None,
                groups: Some(vec!["ferrum:analyst".into()]),
            },
            visas: vec![],
            raw_token: None,
        };
        assert!(claims.can_analyze());
        assert!(!claims.can_ingest());
        assert!(!claims.is_admin());
    }
}

#[cfg(test)]
mod jwks_discovery_tests {
    use std::time::Duration;

    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::{fetch_jwks_cached, AuthMiddlewareConfig};

    const JWKS: &str = r#"{"keys":[{"kty":"RSA","alg":"RS256","kid":"test","use":"sig","n":"0vx7agoebGcQSuuPiLJXZptN9nndrQmbXEps2aiAFbWhM78LhWx4cbbfAAtVT86zwu1RK7aPFFxuhDR1L6tSoc_BJECPebWKRXjBZCiFV4n3oknjhMstn64tZ_2W-5JsGY4Hc5n9yBXArwl93lqt7_RN5w6Cf0h4QyQ5v-65YGjQR0_FDW2QvzqY368QQMicAtaSqzs8KJZgnYb9c7d0zgdAZHzu6qMQvRL5hajrn1n91CbOpbISD08qNLyrdkt-bFTWhAI4vMQFh6WeZu0fM4lFd2NcRwr3XPksINHaQ-G_xBniIqbw0Ls1jF44-csFCur-kEgU8awapJzKnqDKgw","e":"AQAB"}]}"#;

    fn external_cfg(issuer: &str, jwks_url: Option<&str>) -> AuthMiddlewareConfig {
        AuthMiddlewareConfig {
            jwt_secret: None,
            issuer: Some(issuer.to_string()),
            jwks_url: jwks_url.map(str::to_string),
            jwks_file: None,
            jwks_cache_ttl: Duration::from_secs(3600),
            passport_endpoints: Vec::new(),
            require_auth: true,
            max_token_age_hours: 24,
            revocation_check: None,
            use_clearinghouse: false,
            audience: None,
            external_mode: true,
            trusted_issuers: Vec::new(),
            visa_issuer: None,
            visa_jwks_url: None,
            denied_audit: None,
        }
    }

    #[tokio::test]
    async fn external_mode_discovers_jwks_when_no_url_is_set() {
        let server = MockServer::start().await;
        let issuer = server.uri();
        let jwks_uri = format!("{issuer}/jwks.json");
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "issuer": issuer,
                "jwks_uri": jwks_uri,
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/jwks.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string(JWKS))
            .mount(&server)
            .await;
        let set = fetch_jwks_cached(&external_cfg(&issuer, None), true)
            .await
            .expect("discover");
        assert_eq!(set.keys.len(), 1);
    }

    #[tokio::test]
    async fn discovery_fails_closed_on_issuer_mismatch_missing_uri_or_scheme_change() {
        let mismatch = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "issuer": "https://other.example",
                "jwks_uri": format!("{}/jwks.json", mismatch.uri()),
            })))
            .mount(&mismatch)
            .await;
        assert!(
            fetch_jwks_cached(&external_cfg(&mismatch.uri(), None), true)
                .await
                .is_err()
        );

        let missing = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "issuer": missing.uri(),
            })))
            .mount(&missing)
            .await;
        assert!(fetch_jwks_cached(&external_cfg(&missing.uri(), None), true)
            .await
            .is_err());

        let upgraded = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "issuer": upgraded.uri(),
                "jwks_uri": "https://evil.example/jwks.json",
            })))
            .mount(&upgraded)
            .await;
        Mock::given(method("GET"))
            .and(path("/jwks.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string(JWKS))
            .expect(0)
            .mount(&upgraded)
            .await;
        assert!(
            fetch_jwks_cached(&external_cfg(&upgraded.uri(), None), true)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn explicit_jwks_url_skips_discovery_and_builtin_mode_does_not_discover() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/jwks.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string(JWKS))
            .mount(&server)
            .await;
        let jwks_url = format!("{}/jwks.json", server.uri());
        let set = fetch_jwks_cached(&external_cfg(&server.uri(), Some(&jwks_url)), true)
            .await
            .expect("explicit url");
        assert_eq!(set.keys.len(), 1);

        let mut builtin = external_cfg(&server.uri(), None);
        builtin.external_mode = false;
        assert!(fetch_jwks_cached(&builtin, true).await.is_err());
    }
}

#[cfg(test)]
mod trusted_issuer_tests {
    use super::*;
    use crate::config::{parse_trusted_issuers, AuthConfig, TrustedIssuer};

    fn issuer(iss: &str, jwks: &str) -> TrustedIssuer {
        TrustedIssuer {
            issuer: iss.into(),
            jwks_url: jwks.into(),
        }
    }

    #[test]
    fn the_visas_are_asked_at_the_broker_that_made_the_token() {
        let cfg = AuthMiddlewareConfig {
            issuer: Some("https://own.example/".into()),
            trusted_issuers: vec![issuer("https://za.example", "https://za.example/jwks.json")],
            ..AuthMiddlewareConfig::demo()
        };
        let ask = |iss| issuer_to_ask(&cfg, iss).unwrap();
        assert_eq!(ask(Some("https://za.example/")), "https://za.example");
        assert_eq!(ask(Some("https://own.example")), "https://own.example");
        // Never an address that only the token names.
        assert_eq!(ask(Some("https://evil.example")), "https://own.example");
        assert_eq!(ask(None), "https://own.example");
    }

    #[test]
    fn a_pair_needs_both_halves_and_a_fetchable_jwks() {
        assert!(issuer(
            "https://broker.za.example",
            "https://broker.za.example/jwks.json"
        )
        .is_usable());
        assert!(!issuer("https://broker.za.example", "").is_usable());
        assert!(!issuer("", "https://broker.za.example/jwks.json").is_usable());
        // A file path is not fetched here: an issuer never borrows another's keys by
        // pointing at something this node happens to have lying about.
        assert!(!issuer("https://broker.za.example", "/etc/ferrum/jwks.json").is_usable());
    }

    #[test]
    fn the_environment_list_takes_pairs_and_drops_the_rest() {
        let parsed = parse_trusted_issuers(
            "https://a.example=https://a.example/jwks.json, nonsense ,\n\
             https://b.example=https://b.example/keys?v=2",
        );
        assert_eq!(parsed.len(), 2, "{parsed:?}");
        assert_eq!(parsed[0].issuer, "https://a.example");
        // Split on the first '=' only: a query string may hold one.
        assert_eq!(parsed[1].jwks_url, "https://b.example/keys?v=2");
    }

    #[test]
    fn the_primary_issuer_is_not_trusted_twice_and_duplicates_fall_away() {
        let cfg = AuthConfig {
            issuer: Some("https://broker.de.example/".into()),
            trusted_issuers: vec![
                issuer(
                    "https://broker.de.example",
                    "https://broker.de.example/jwks.json",
                ),
                issuer(
                    "https://broker.za.example",
                    "https://broker.za.example/jwks.json",
                ),
                issuer(
                    "https://broker.za.example/",
                    "https://broker.za.example/jwks.json",
                ),
            ],
            ..Default::default()
        };
        let mw = AuthMiddlewareConfig::from_crate_config(&cfg);
        assert_eq!(mw.trusted_issuers.len(), 1, "{:?}", mw.trusted_issuers);
        assert_eq!(mw.trusted_issuers[0].issuer, "https://broker.za.example");
    }

    #[test]
    fn both_brokers_are_accepted_and_nothing_else_is() {
        let cfg = AuthConfig {
            issuer: Some("https://broker.de.example".into()),
            trusted_issuers: vec![issuer(
                "https://broker.za.example/",
                "https://broker.za.example/jwks.json",
            )],
            ..Default::default()
        };
        let mw = AuthMiddlewareConfig::from_crate_config(&cfg);
        let accepted = accepted_issuers(&mw);
        assert_eq!(
            accepted,
            vec![
                "https://broker.de.example".to_string(),
                "https://broker.za.example".to_string()
            ]
        );
        assert!(!accepted.iter().any(|i| i == "https://broker.evil.example"));
    }

    #[test]
    fn a_node_without_a_configured_issuer_keeps_its_old_behaviour() {
        let mw = AuthMiddlewareConfig::from_crate_config(&AuthConfig::default());
        assert!(accepted_issuers(&mw).is_empty());
    }
}
