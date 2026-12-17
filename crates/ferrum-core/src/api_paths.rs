// SPDX-License-Identifier: Apache-2.0
//! Split between GA4GH paths and Ferrum-only paths (ADR-042).
//!
//! Each service crate returns two routers: `spec` carries only what the released GA4GH
//! specification defines and is mounted at `/ga4gh/<product>/<version>`; `ext` carries
//! Ferrum-only endpoints and is mounted at `/api/v1/<product>`. v0.4.x also answered
//! `ext` under the GA4GH prefix as deprecated aliases; those are gone since v0.5.0 (G7).

use axum::Router;

/// Routers of one service, split by ADR-042.
pub struct ServiceRouters {
    /// Routes the GA4GH specification defines. Mount at `/ga4gh/<product>/<version>`.
    pub spec: Router,
    /// Ferrum-only routes. Mount at `/api/v1/<product>`.
    pub ext: Router,
    /// False for "not configured" placeholders, whose routers both carry a fallback and
    /// cannot be merged into one router.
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

/// Mount a service: `spec` at `ga4gh_prefix`, `ext` at `api_prefix`. Nothing of `ext` is
/// answered under the GA4GH prefix.
pub fn mount_service(
    app: Router,
    ga4gh_prefix: &'static str,
    api_prefix: &'static str,
    routers: ServiceRouters,
) -> Router {
    let ServiceRouters { spec, ext, .. } = routers;
    app.nest(ga4gh_prefix, spec).nest(api_prefix, ext)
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

    async fn call(app: &Router, method: Method, path: &str) -> StatusCode {
        app.clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn spec_under_ga4gh_and_ext_under_api_only() {
        let app = mount_service(Router::new(), "/ga4gh/x/v1", "/api/v1/x", routers());
        assert_eq!(
            call(&app, Method::GET, "/ga4gh/x/v1/service-info").await,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, Method::GET, "/api/v1/x/things/7/extra").await,
            StatusCode::OK
        );
        // No aliases (G7): the Ferrum-only route is not answered under the GA4GH prefix,
        // and the spec route is not repeated under /api/v1.
        assert_eq!(
            call(&app, Method::GET, "/ga4gh/x/v1/things/7/extra").await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&app, Method::GET, "/api/v1/x/service-info").await,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn same_path_keeps_spec_and_ext_methods_apart() {
        let r = ServiceRouters::new(
            Router::new().route("/objects/:id", get(|| async { "get" })),
            Router::new().route("/objects/:id", axum::routing::delete(|| async { "del" })),
        );
        let app = mount_service(Router::new(), "/ga4gh/x/v1", "/api/v1/x", r);
        assert_eq!(
            call(&app, Method::GET, "/ga4gh/x/v1/objects/1").await,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, Method::DELETE, "/ga4gh/x/v1/objects/1").await,
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert_eq!(
            call(&app, Method::DELETE, "/api/v1/x/objects/1").await,
            StatusCode::OK
        );
    }
}
