// SPDX-License-Identifier: Apache-2.0
//! Split between GA4GH paths and Ferrum-only paths (ADR-039).
//!
//! Each service crate returns two routers: `spec` carries only what the released GA4GH
//! specification defines and is mounted at `/ga4gh/<product>/<version>`; `ext` carries
//! Ferrum-only endpoints and is mounted at `/api/v1/<product>`. During the migration
//! release the gateway also serves `ext` under the GA4GH prefix through
//! [`deprecated_alias`], which marks every response with RFC 9745 / RFC 8594 headers.

use axum::extract::{MatchedPath, OriginalUri, Request};
use axum::http::{header, HeaderName, HeaderValue};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::Router;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

/// Routers of one service, split by ADR-039.
pub struct ServiceRouters {
    /// Routes the GA4GH specification defines. Mount at `/ga4gh/<product>/<version>`.
    pub spec: Router,
    /// Ferrum-only routes. Mount at `/api/v1/<product>`.
    pub ext: Router,
    /// False for "not configured" placeholders, whose routers both carry a fallback and
    /// cannot be merged; the gateway then mounts them side by side without aliases.
    pub aliasable: bool,
}

impl ServiceRouters {
    pub fn new(spec: Router, ext: Router) -> Self {
        Self {
            spec,
            ext,
            aliasable: true,
        }
    }

    /// Placeholder pair for a service that is enabled but has no backing store.
    pub fn unconfigured(spec: Router, ext: Router) -> Self {
        Self {
            spec,
            ext,
            aliasable: false,
        }
    }

    /// Both route sets in one router, for a standalone binary or test that serves one
    /// product at its root.
    pub fn combined(self) -> Router {
        if self.aliasable {
            self.spec.merge(self.ext)
        } else {
            self.spec
        }
    }
}

/// Mount a service: `spec` at `ga4gh_prefix`, `ext` at `api_prefix`. With `keep_aliases`
/// the `ext` routes are also answered under `ga4gh_prefix`, marked deprecated.
pub fn mount_service(
    app: Router,
    ga4gh_prefix: &'static str,
    api_prefix: &'static str,
    routers: ServiceRouters,
    keep_aliases: bool,
) -> Router {
    let ServiceRouters {
        spec,
        ext,
        aliasable,
    } = routers;
    let ga4gh = if keep_aliases && aliasable {
        spec.merge(deprecated_alias(ext.clone(), ga4gh_prefix, api_prefix))
    } else {
        spec
    };
    app.nest(ga4gh_prefix, ga4gh).nest(api_prefix, ext)
}

/// Date the aliases were deprecated (RFC 9745 `@` epoch seconds): 2026-12-15T00:00:00Z.
pub const EXTENSION_ALIAS_DEPRECATED_AT: i64 = 1_797_292_800;
/// Planned removal of the aliases (RFC 8594 HTTP-date).
pub const EXTENSION_ALIAS_SUNSET: &str = "Fri, 15 Jan 2027 00:00:00 GMT";

const MAX_WARNED_ROUTES: usize = 512;

fn warned_routes() -> &'static Mutex<HashSet<String>> {
    static WARNED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    WARNED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Successor of an aliased request path: `old_prefix` replaced by `new_prefix`, query kept.
pub fn successor_path(
    path: &str,
    query: Option<&str>,
    old_prefix: &str,
    new_prefix: &str,
) -> String {
    let rest = path.strip_prefix(old_prefix).unwrap_or(path);
    let mut out = format!("{}{}", new_prefix.trim_end_matches('/'), rest);
    if let Some(q) = query.filter(|q| !q.is_empty()) {
        out.push('?');
        out.push_str(q);
    }
    out
}

/// Serve `router` unchanged, but add `Deprecation`, `Sunset` and a `successor-version`
/// `Link` to every response, and log one warning per route.
pub fn deprecated_alias(
    router: Router,
    old_prefix: &'static str,
    new_prefix: &'static str,
) -> Router {
    router.layer(middleware::from_fn(move |req: Request, next: Next| async move {
        let uri = req
            .extensions()
            .get::<OriginalUri>()
            .map(|u| u.0.clone())
            .unwrap_or_else(|| req.uri().clone());
        let successor = successor_path(uri.path(), uri.query(), old_prefix, new_prefix);
        let route = req
            .extensions()
            .get::<MatchedPath>()
            .map(|m| m.as_str().to_string())
            .unwrap_or_else(|| uri.path().to_string());
        let key = format!("{} {}", req.method(), route);
        let first = warned_routes()
            .lock()
            .map(|mut set| set.len() < MAX_WARNED_ROUTES && set.insert(key.clone()))
            .unwrap_or(false);
        if first {
            tracing::warn!(
                route = %key,
                successor = %successor,
                "deprecated GA4GH-path alias of a Ferrum-only endpoint (ADR-039); use the /api/v1 path"
            );
        }

        let mut res: Response = next.run(req).await;
        let headers = res.headers_mut();
        if let Ok(v) = HeaderValue::from_str(&format!("@{EXTENSION_ALIAS_DEPRECATED_AT}")) {
            headers.insert(HeaderName::from_static("deprecation"), v);
        }
        headers.insert(
            HeaderName::from_static("sunset"),
            HeaderValue::from_static(EXTENSION_ALIAS_SUNSET),
        );
        if let Ok(v) = HeaderValue::from_str(&format!("<{successor}>; rel=\"successor-version\"")) {
            headers.append(header::LINK, v);
        }
        res
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, StatusCode};
    use axum::routing::get;
    use tower::ServiceExt;

    fn routers() -> ServiceRouters {
        ServiceRouters::new(
            Router::new().route("/service-info", get(|| async { "spec" })),
            Router::new().route("/things/:id/extra", get(|| async { "ext" })),
        )
    }

    async fn call(app: &Router, path: &str) -> (StatusCode, axum::http::HeaderMap) {
        let res = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::GET)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        (res.status(), res.headers().clone())
    }

    #[test]
    fn successor_keeps_rest_and_query() {
        assert_eq!(
            successor_path(
                "/ga4gh/drs/v1/objects/a/stream",
                Some("x=1"),
                "/ga4gh/drs/v1",
                "/api/v1/drs"
            ),
            "/api/v1/drs/objects/a/stream?x=1"
        );
        assert_eq!(
            successor_path("/ga4gh/tes/v1/demo", None, "/ga4gh/tes/v1", "/api/v1/tes"),
            "/api/v1/tes/demo"
        );
    }

    #[tokio::test]
    async fn spec_and_new_paths_carry_no_deprecation() {
        let app = mount_service(Router::new(), "/ga4gh/x/v1", "/api/v1/x", routers(), true);
        let (s, h) = call(&app, "/ga4gh/x/v1/service-info").await;
        assert_eq!(s, StatusCode::OK);
        assert!(h.get("deprecation").is_none());
        let (s, h) = call(&app, "/api/v1/x/things/7/extra").await;
        assert_eq!(s, StatusCode::OK);
        assert!(h.get("deprecation").is_none());
        // The spec route is not repeated under /api/v1.
        let (s, _) = call(&app, "/api/v1/x/service-info").await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn alias_is_marked_deprecated_with_successor_link() {
        let app = mount_service(Router::new(), "/ga4gh/x/v1", "/api/v1/x", routers(), true);
        let (s, h) = call(&app, "/ga4gh/x/v1/things/7/extra?q=1").await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(h.get("deprecation").unwrap(), "@1797292800");
        assert_eq!(h.get("sunset").unwrap(), EXTENSION_ALIAS_SUNSET);
        assert_eq!(
            h.get(header::LINK).unwrap(),
            "</api/v1/x/things/7/extra?q=1>; rel=\"successor-version\""
        );
    }

    #[tokio::test]
    async fn without_aliases_the_ga4gh_path_has_only_the_spec() {
        let app = mount_service(Router::new(), "/ga4gh/x/v1", "/api/v1/x", routers(), false);
        let (s, _) = call(&app, "/ga4gh/x/v1/things/7/extra").await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        let (s, _) = call(&app, "/api/v1/x/things/7/extra").await;
        assert_eq!(s, StatusCode::OK);
    }

    #[tokio::test]
    async fn same_path_with_spec_and_ext_methods_merges() {
        let r = ServiceRouters::new(
            Router::new().route("/objects/:id", get(|| async { "get" })),
            Router::new().route("/objects/:id", axum::routing::delete(|| async { "del" })),
        );
        let app = mount_service(Router::new(), "/ga4gh/x/v1", "/api/v1/x", r, true);
        let (s, h) = call(&app, "/ga4gh/x/v1/objects/1").await;
        assert_eq!(s, StatusCode::OK);
        assert!(h.get("deprecation").is_none());
        let res = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::DELETE)
                    .uri("/ga4gh/x/v1/objects/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(res.headers().get("deprecation").is_some());
    }
}
