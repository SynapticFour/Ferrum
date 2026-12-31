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
    // A nested "/" answers at the prefix without a trailing slash only. Clients also join a base
    // URL and "/", so that address leads there too (Beacon's root was 404 until v0.5.21).
    app.route(
        &format!("{ga4gh_prefix}/"),
        axum::routing::get(
            move || async move { axum::response::Redirect::permanent(ga4gh_prefix) },
        ),
    )
    .nest(ga4gh_prefix, with_prefixed_redirects(spec, ga4gh_prefix))
    .nest(api_prefix, with_prefixed_redirects(ext, api_prefix))
}

/// Repair a redirect a nested router built without knowing where it is mounted.
///
/// utoipa-swagger-ui registers its own route for the path without a trailing slash and
/// answers 303 to the path it was constructed with -- "/swagger-ui/". Inside a nested
/// router that path is relative, but the Location header is not: a visitor who typed
/// /ga4gh/trs/v2/swagger-ui was sent to /swagger-ui/ at the host root, which is a 404.
/// Every published GA4GH reference page of this gateway had that hole.
///
/// The route itself cannot simply be overridden -- two routes on one path make axum panic
/// at startup -- and the nested router genuinely does not know its prefix. This function
/// does, because mounting is the one place that knows both, so it puts the prefix back on
/// a Location that points inside this service.
fn with_prefixed_redirects(router: Router, prefix: &'static str) -> Router {
    router.layer(axum::middleware::map_response(
        move |mut response: axum::response::Response| async move {
            let Some(location) = response.headers().get(axum::http::header::LOCATION) else {
                return response;
            };
            let Ok(target) = location.to_str() else {
                return response;
            };
            // Only a root-relative target can have lost a prefix. An absolute URL was
            // chosen deliberately, and a relative one already resolves against the
            // request, so neither is ours to touch.
            if !target.starts_with('/') || target.starts_with("//") {
                return response;
            }
            // Already prefixed: either the handler knew, or this ran twice.
            if target == prefix || target.starts_with(&format!("{prefix}/")) {
                return response;
            }
            let fixed = format!("{prefix}{target}");
            if let Ok(value) = axum::http::HeaderValue::from_str(&fixed) {
                response
                    .headers_mut()
                    .insert(axum::http::header::LOCATION, value);
            }
            response
        },
    ))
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

    /// Beacon's framework has its root document at "/". Both spellings of the base lead to it.
    #[tokio::test]
    async fn the_root_document_answers_with_and_without_a_slash() {
        let r = ServiceRouters::new(
            Router::new().route("/", get(|| async { "root" })),
            Router::new(),
        );
        let app = mount_service(Router::new(), "/ga4gh/x/v2", "/api/v1/x", r);
        assert_eq!(call(&app, Method::GET, "/ga4gh/x/v2").await, StatusCode::OK);
        assert_eq!(
            location(&app, "/ga4gh/x/v2/").await.as_deref(),
            Some("/ga4gh/x/v2")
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

    /// The Location header of a GET, if there is one.
    async fn location(app: &Router, path: &str) -> Option<String> {
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::GET)
                    .uri(path)
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        response
            .headers()
            .get(axum::http::header::LOCATION)
            .map(|v| v.to_str().expect("ascii location").to_string())
    }

    /// What a visitor meets when they leave the trailing slash off a reference page.
    ///
    /// On the public demo, /ga4gh/trs/v2/swagger-ui answered 303 to /swagger-ui/ at the
    /// host root, which is a 404. Six published GA4GH reference pages, all the same.
    #[tokio::test]
    async fn a_redirect_from_inside_a_service_keeps_the_service_prefix() {
        let inner = Router::new().route(
            "/swagger-ui",
            get(|| async { axum::response::Redirect::temporary("/swagger-ui/") }),
        );
        let app = mount_service(
            Router::new(),
            "/ga4gh/trs/v2",
            "/api/v1/trs",
            ServiceRouters::new(inner, Router::new()),
        );
        assert_eq!(
            location(&app, "/ga4gh/trs/v2/swagger-ui").await.as_deref(),
            Some("/ga4gh/trs/v2/swagger-ui/")
        );
    }

    #[tokio::test]
    async fn a_redirect_that_already_knows_the_prefix_is_left_alone() {
        for target in ["/ga4gh/trs/v2/elsewhere", "/ga4gh/trs/v2"] {
            let inner = Router::new().route(
                "/go",
                get(move || async move { axum::response::Redirect::temporary(target) }),
            );
            let app = mount_service(
                Router::new(),
                "/ga4gh/trs/v2",
                "/api/v1/trs",
                ServiceRouters::new(inner, Router::new()),
            );
            assert_eq!(
                location(&app, "/ga4gh/trs/v2/go").await.as_deref(),
                Some(target)
            );
        }
    }

    #[tokio::test]
    async fn an_address_somewhere_else_is_not_rewritten() {
        // An absolute URL was chosen deliberately; a protocol-relative one leaves the
        // host entirely. Neither is a prefix that went missing.
        for target in ["https://example.org/elsewhere", "//example.org/elsewhere"] {
            let inner = Router::new().route(
                "/go",
                get(move || async move { axum::response::Redirect::temporary(target) }),
            );
            let app = mount_service(
                Router::new(),
                "/ga4gh/trs/v2",
                "/api/v1/trs",
                ServiceRouters::new(inner, Router::new()),
            );
            assert_eq!(
                location(&app, "/ga4gh/trs/v2/go").await.as_deref(),
                Some(target)
            );
        }
    }

    #[tokio::test]
    async fn the_other_prefix_is_repaired_too() {
        let ext = Router::new().route(
            "/go",
            get(|| async { axum::response::Redirect::temporary("/landing") }),
        );
        let app = mount_service(
            Router::new(),
            "/ga4gh/trs/v2",
            "/api/v1/trs",
            ServiceRouters::new(Router::new(), ext),
        );
        assert_eq!(
            location(&app, "/api/v1/trs/go").await.as_deref(),
            Some("/api/v1/trs/landing")
        );
    }

    #[tokio::test]
    async fn a_response_without_a_redirect_is_untouched() {
        let inner = Router::new().route("/plain", get(|| async { "hello" }));
        let app = mount_service(
            Router::new(),
            "/ga4gh/trs/v2",
            "/api/v1/trs",
            ServiceRouters::new(inner, Router::new()),
        );
        assert_eq!(location(&app, "/ga4gh/trs/v2/plain").await, None);
        assert_eq!(
            call(&app, Method::GET, "/ga4gh/trs/v2/plain").await,
            StatusCode::OK
        );
    }
}
