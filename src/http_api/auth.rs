//! One authentication boundary for REST and mounted MCP. Credentials never enter logs.

use std::net::SocketAddr;

use axum::{
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use ring::hmac;

use crate::{AppError, access::AccessRole};

#[derive(Clone)]
pub(crate) struct HttpAuth {
    key: hmac::Key,
    credentials: Vec<(AccessRole, hmac::Tag)>,
    /// `RAG_HTTP_ALLOWED_ORIGINS`; `None` when unset.
    allowed_origins: Option<std::sync::Arc<[String]>>,
}

/// Origins of the repository's own dev web UI (`web-svelte/vite.config.ts`).
/// Accepted without configuration only when a bearer token is required.
const DEFAULT_UI_ORIGINS: &[&str] = &["http://127.0.0.1:5174", "http://localhost:5174"];

/// Non-secret description of how this listener authenticates.
///
/// The effective posture used to be knowable only by reading the service
/// environment, so an operator could not tell token-required from
/// loopback-trusted without shell-diving the launchd plist. `Default` is
/// loopback-trusted: no token was read, so none may be claimed.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct AuthPosture {
    /// False in loopback-trusted mode, where every local caller is admin.
    pub tokens_required: bool,
    pub roles_configured: Vec<&'static str>,
}

impl HttpAuth {
    #[cfg(test)]
    pub(super) fn local_for_tests() -> Self {
        Self::from_tokens(None, None, None, None).expect("no tokens is always a valid auth config")
    }
    pub(crate) fn from_config(config: &crate::config::Config) -> Result<Self, AppError> {
        Ok(Self::from_tokens(
            config.http_read_token.as_ref().map(|t| t.expose()),
            config.http_write_token.as_ref().map(|t| t.expose()),
            config.http_sync_token.as_ref().map(|t| t.expose()),
            config.http_admin_token.as_ref().map(|t| t.expose()),
        )?
        .with_allowed_origins(config.http_allowed_origins.as_deref()))
    }

    /// Replace the origin allow list with a comma-separated one (`None` keeps the default).
    pub(crate) fn with_allowed_origins(mut self, raw: Option<&str>) -> Self {
        self.allowed_origins = raw.map(|raw| {
            raw.split(',')
                .map(|origin| origin.trim().trim_end_matches('/').to_ascii_lowercase())
                .filter(|origin| !origin.is_empty())
                .collect()
        });
        self
    }

    /// A cross-origin caller is accepted only from the configured list; without
    /// one, only the dev web UI and only when the request must carry a token.
    fn origin_allowed(&self, origin: &str) -> bool {
        let origin = origin.trim_end_matches('/').to_ascii_lowercase();
        match &self.allowed_origins {
            Some(list) => list.contains(&origin),
            None => !self.credentials.is_empty() && DEFAULT_UI_ORIGINS.contains(&origin.as_str()),
        }
    }

    fn from_tokens(
        read: Option<&str>,
        write: Option<&str>,
        sync: Option<&str>,
        admin: Option<&str>,
    ) -> Result<Self, AppError> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, b"rag-mcp HTTP credential fingerprint v1");
        let mut credentials: Vec<(AccessRole, hmac::Tag)> = Vec::new();
        for (role, token) in [
            (AccessRole::Read, read),
            (AccessRole::Write, write),
            (AccessRole::Sync, sync),
            (AccessRole::Admin, admin),
        ] {
            let name = role.env_name();
            if let Some(token) = token {
                let unpadded = token.trim_end_matches('=');
                if !(32..=4096).contains(&token.len())
                    || unpadded.is_empty()
                    || !unpadded
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-._~+/".contains(&c))
                {
                    return Err(AppError::invalid(format!(
                        "{name} must contain 32..4096 valid Bearer token characters"
                    )));
                }
                let tag = hmac::sign(&key, token.as_bytes());
                if credentials
                    .iter()
                    .any(|(_, existing)| existing.as_ref() == tag.as_ref())
                {
                    return Err(AppError::invalid(
                        "HTTP tokens for different roles must be distinct",
                    ));
                }
                credentials.push((role, tag));
            }
        }
        Ok(Self {
            key,
            credentials,
            allowed_origins: None,
        })
    }

    pub(crate) fn validate_bind(&self, bind: SocketAddr) -> Result<(), AppError> {
        if !bind.ip().is_loopback() && self.credentials.is_empty() {
            return Err(AppError::config(
                "non-loopback HTTP/MCP requires RAG_HTTP_READ_TOKEN, \
            RAG_HTTP_WRITE_TOKEN, RAG_HTTP_SYNC_TOKEN or RAG_HTTP_ADMIN_TOKEN; configure credentials before remote \
            startup",
            ));
        }
        Ok(())
    }

    pub(crate) fn posture(&self) -> AuthPosture {
        AuthPosture {
            tokens_required: !self.credentials.is_empty(),
            roles_configured: self
                .credentials
                .iter()
                .map(|(role, _)| role.env_name())
                .collect(),
        }
    }

    fn authenticate(&self, headers: &axum::http::HeaderMap) -> Option<AccessRole> {
        if self.credentials.is_empty() {
            // Only a loopback listener may use this mode (validated before bind).
            return Some(AccessRole::Admin);
        }
        let mut values = headers.get_all(header::AUTHORIZATION).iter();
        let value = values.next()?.to_str().ok()?;
        if values.next().is_some() {
            return None;
        }
        let (scheme, token) = value.split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("bearer") || token.len() > 4096 {
            return None;
        }
        self.credentials.iter().find_map(|(role, expected)| {
            hmac::verify(&self.key, token.as_bytes(), expected.as_ref())
                .is_ok()
                .then_some(*role)
        })
    }
}

/// Replication endpoints dedicated to replicas (and admins).
const SYNC_HTTP_ROUTES: &[(&str, &str)] = &[
    ("POST", "/v1/sync/register"),
    ("POST", "/v1/sync/push"),
    ("GET", "/v1/sync/pull"),
    ("POST", "/v1/sync/ack"),
];

/// Routes that require admin on purpose (operations, jobs).
/// Listed so the route-catalog test can tell them from unclassified routes.
const ADMIN_HTTP_ROUTES: &[(&str, &str)] = &[
    ("POST", "/v1/jobs/sync"),
    ("DELETE", "/v1/jobs/{id}"),
    ("POST", "/v1/jobs/{id}/requeue"),
    ("POST", "/v1/operations/checkpoint"),
    ("POST", "/v1/operations/backup"),
];

/// Unknown/new routes require admin until explicitly classified.
fn required_http_role(method: &Method, path: &str) -> AccessRole {
    classified_http_role(method, path).unwrap_or(AccessRole::Admin)
}

fn route_allows(role: AccessRole, method: &Method, path: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD) && path == "/v1/sync/status" {
        return role.satisfies(AccessRole::Read) || role == AccessRole::Sync;
    }
    role.satisfies(required_http_role(method, path))
}

/// Role for a route that is explicitly classified; `None` means "unknown".
fn classified_http_role(method: &Method, path: &str) -> Option<AccessRole> {
    if SYNC_HTTP_ROUTES
        .iter()
        .any(|(m, pattern)| *m == method.as_str() && route_matches(pattern, path))
    {
        return Some(AccessRole::Sync);
    }
    if ADMIN_HTTP_ROUTES
        .iter()
        .any(|(m, pattern)| *m == method.as_str() && route_matches(pattern, path))
    {
        return Some(AccessRole::Admin);
    }
    non_admin_http_role(method, path)
}

/// `{id}` matches one non-empty path segment.
fn route_matches(pattern: &str, path: &str) -> bool {
    let mut want = pattern.split('/');
    let mut got = path.split('/');
    loop {
        match (want.next(), got.next()) {
            (None, None) => return true,
            (Some("{id}"), Some(segment)) if !segment.is_empty() => {}
            (Some(a), Some(b)) if a == b => {}
            _ => return false,
        }
    }
}

fn non_admin_http_role(method: &Method, path: &str) -> Option<AccessRole> {
    if is_mcp_path(path) {
        // The MCP dispatcher checks the actual tool using this authenticated role.
        return Some(AccessRole::Read);
    }
    if matches!(*method, Method::GET | Method::HEAD)
        && (matches!(
            path,
            "/health"
                | "/live"
                | "/ready"
                | "/v1/status"
                | "/v1/doctor"
                | "/v1/activity"
                | "/v1/runtime"
                | "/v1/calls"
                | "/v1/agents"
                | "/v1/version"
                | "/v1/capabilities"
                | "/v1/routes"
                | "/v1/projects"
                | "/v1/project-home"
                | "/v1/graph"
                | "/v1/code/map"
                | "/v1/code/source"
                | "/v1/code/impact"
                | "/v1/code/path"
                | "/v1/code/changes"
                | "/v1/neighbors"
                | "/v1/find"
                | "/v1/document"
                | "/v1/documents"
                | "/v1/source-file"
                | "/v1/wiki"
                | "/v1/backlinks"
                | "/v1/wiki-review"
                | "/v1/wiki-proposals"
                | "/v1/expand-chunks"
                | "/v1/find-similar"
                | "/v1/revisions"
                | "/v1/revisions/snapshot"
                | "/v1/revisions/diff"
                | "/v1/ops-log"
                | "/v1/taxonomy"
                | "/v1/wings"
                | "/v1/rooms"
                | "/v1/llm-status"
                | "/v1/embedding-manifest"
                | "/v1/reembed-status"
                | "/v1/resources"
                | "/v1/diary"
                | "/v1/kg"
                | "/v1/kg/timeline"
                | "/v1/kg/stats"
                | "/v1/tunnels"
                | "/v1/lint-wiki"
                | "/v1/eval/history"
                | "/v1/eval/feedback"
                | "/v1/eval/runs"
                | "/v1/eval/labels"
                | "/v1/eval/traces"
                | "/v1/eval/prompts"
                | "/v1/eval/export"
                | "/v1/knowledge"
                | "/v1/knowledge/views"
                | "/v1/sync/status"
                | "/v1/jobs"
        ) || path
            .strip_prefix("/v1/jobs/")
            .is_some_and(|id| !id.is_empty() && !id.contains('/'))
            || path
                .strip_prefix("/v1/eval/labels/")
                .is_some_and(|id| !id.is_empty() && id != "claim")
            || path
                .strip_prefix("/v1/eval/traces/")
                .is_some_and(|id| !id.is_empty())
            || path
                .strip_prefix("/v1/eval/prompts/")
                .is_some_and(|id| !id.is_empty()))
    {
        return Some(AccessRole::Read);
    }
    Some(match (method.as_str(), path) {
        ("POST", "/v1/search" | "/v1/pack-context" | "/v1/multi-get") => AccessRole::Read,
        ("PUT" | "POST", "/v1/wiki")
        | (
            "POST",
            "/v1/revisions/restore"
            | "/v1/wiki-proposals"
            | "/v1/eval/feedback"
            | "/v1/eval/feedback/run"
            | "/v1/eval/runs/compare"
            | "/v1/eval/labels"
            | "/v1/eval/labels/claim"
            | "/v1/eval/traces"
            | "/v1/eval/judge"
            | "/v1/eval/online"
            | "/v1/eval/replay"
            | "/v1/eval/prompts",
        ) => AccessRole::Write,
        ("PUT", path) if path.starts_with("/v1/eval/labels/") => AccessRole::Write,
        ("PUT", "/v1/knowledge") | ("POST", "/v1/knowledge/views" | "/v1/ingest/url") => {
            AccessRole::Write
        }
        _ => return None,
    })
}

pub(super) async fn enforce_auth(
    State(auth): State<HttpAuth>,
    mut request: Request,
    next: Next,
) -> Response {
    let mut origin_values = request.headers().get_all(header::ORIGIN).iter();
    let origin = match (origin_values.next(), origin_values.next()) {
        (None, _) => None,
        (Some(_), Some(_)) => {
            return denied(
                &request,
                StatusCode::FORBIDDEN,
                "ORIGIN_FORBIDDEN",
                "multiple Origin headers are not allowed",
            );
        }
        (Some(value), None) => match value.to_str() {
            Ok(s) => Some(s.to_owned()),
            Err(_) => {
                return denied(
                    &request,
                    StatusCode::FORBIDDEN,
                    "ORIGIN_FORBIDDEN",
                    "invalid Origin header",
                );
            }
        },
    };
    let cross_origin =
        origin.filter(|origin| !same_origin(origin, request.headers(), request.uri().scheme_str()));
    if let Some(origin) = cross_origin.as_deref()
        && !auth.origin_allowed(origin)
    {
        // A page served from another origin must not reach a handler at all:
        // loopback-trust mode would hand it Admin, and with tokens the browser
        // is still not a caller this gateway was configured for.
        return denied(
            &request,
            StatusCode::FORBIDDEN,
            "CROSS_ORIGIN",
            "cross-origin requests are accepted only from RAG_HTTP_ALLOWED_ORIGINS",
        );
    }
    // CORS is offered only to an allowed foreign origin.
    let cors_origin = cross_origin;
    // Browser preflight carries no credential and never reaches a data handler.
    if request.method() == Method::OPTIONS && cors_origin.is_some() {
        let mut response = StatusCode::NO_CONTENT.into_response();
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, HEAD, POST, PUT, DELETE, OPTIONS"),
        );
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static(
                "Authorization, \
        Content-Type, If-Match, X-Request-Id, X-Rag-Client-Host, MCP-Protocol-Version, \
        MCP-Session-Id",
            ),
        );
        return with_cors(response, cors_origin.as_deref());
    }
    let Some(role) = auth.authenticate(request.headers()) else {
        let response = denied(
            &request,
            StatusCode::UNAUTHORIZED,
            "AUTH_REQUIRED",
            "valid bearer token required",
        );
        return with_cors(response, cors_origin.as_deref());
    };
    if !route_allows(role, request.method(), request.uri().path()) {
        let response = denied(
            &request,
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "credential does not permit this operation",
        );
        return with_cors(response, cors_origin.as_deref());
    }
    if request.method() == Method::POST
        && !request.headers().contains_key(header::AUTHORIZATION)
        && !json_content_type(request.headers())
        && !is_mcp_path(request.uri().path())
    {
        // A cross-site form can send a POST without a preflight, but it can set
        // neither this content type nor an Authorization header.
        let response = denied(
            &request,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "CONTENT_TYPE_REQUIRED",
            "POST requires Content-Type: application/json or an Authorization header",
        );
        return with_cors(response, cors_origin.as_deref());
    }
    request.extensions_mut().insert(role);
    request.headers_mut().remove(header::AUTHORIZATION);
    with_cors(next.run(request).await, cors_origin.as_deref())
}

fn is_mcp_path(path: &str) -> bool {
    path == "/mcp" || path.starts_with("/mcp/")
}

fn json_content_type(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
}

/// True when `origin` names the same scheme and authority as the incoming request.
fn same_origin(
    origin: &str,
    headers: &axum::http::HeaderMap,
    request_scheme: Option<&str>,
) -> bool {
    let (origin_scheme, rest) = if let Some(rest) = origin.strip_prefix("http://") {
        ("http", rest)
    } else if let Some(rest) = origin.strip_prefix("https://") {
        ("https", rest)
    } else {
        return false;
    };
    let expected_scheme = request_scheme.unwrap_or("http");
    if !origin_scheme.eq_ignore_ascii_case(expected_scheme) {
        return false;
    }
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('/')
        || authority.contains('?')
        || authority.contains('#')
    {
        return false;
    }
    let mut hosts = headers.get_all(header::HOST).iter();
    match (hosts.next(), hosts.next()) {
        (Some(h), None) => h
            .to_str()
            .ok()
            .is_some_and(|host| host.trim().eq_ignore_ascii_case(authority)),
        _ => false,
    }
}

fn with_cors(mut response: Response, origin: Option<&str>) -> Response {
    if let Some(value) = origin.and_then(|o| HeaderValue::from_str(o).ok()) {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
    }
    response
}

fn denied(request: &Request, status: StatusCode, code: &str, message: &str) -> Response {
    let request_id = request
        .extensions()
        .get::<super::RequestId>()
        .map(|id| id.0.clone())
        .unwrap_or_default();
    let mut response = (status, axum::Json(serde_json::json!({"ok": false, "code": code, "error": message, "request_id": request_id}))).into_response();
    if status == StatusCode::UNAUTHORIZED {
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer realm=\"rag-mcp\""),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    use axum::{
        Router,
        body::{Body, to_bytes},
        routing::get,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn loopback_trust_mode_rejects_cross_origin_and_omits_cors() {
        let app = Router::new()
            .route("/v1/wiki", get(|| async { "read" }))
            .layer(axum::middleware::from_fn_with_state(
                HttpAuth::local_for_tests(),
                enforce_auth,
            ));
        for (origin, expected) in [
            (None, 200),
            (Some("http://127.0.0.1:7432"), 200),
            (Some("http://localhost:9999"), 403),
            (Some("http://127.0.0.1:5174"), 403),
            (Some("https://example.com"), 403),
        ] {
            let mut builder = Request::builder()
                .uri("/v1/wiki")
                .header(header::HOST, "127.0.0.1:7432");
            if let Some(origin) = origin {
                builder = builder.header(header::ORIGIN, origin);
            }
            let response = app
                .clone()
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), expected, "{origin:?}");
            assert!(
                !response
                    .headers()
                    .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
                "{origin:?}"
            );
        }
        let preflight = app
            .oneshot(
                Request::builder()
                    .method("OPTIONS")
                    .uri("/v1/wiki")
                    .header(header::HOST, "127.0.0.1:7432")
                    .header(header::ORIGIN, "http://localhost:9999")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(preflight.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn token_mode_keeps_loopback_cors_behind_bearer() {
        let auth = HttpAuth::from_tokens(Some(READ), None, None, None).unwrap();
        let app = Router::new()
            .route("/v1/wiki", get(|| async { "read" }))
            .layer(axum::middleware::from_fn_with_state(auth, enforce_auth));
        for (token, expected) in [(None, 401), (Some(READ), 200)] {
            let mut builder = Request::builder()
                .uri("/v1/wiki")
                .header(header::HOST, "127.0.0.1:7432")
                .header(header::ORIGIN, "http://localhost:5174");
            if let Some(token) = token {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            let response = app
                .clone()
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), expected);
            assert_eq!(
                response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
                "http://localhost:5174"
            );
        }
    }

    #[tokio::test]
    async fn foreign_origins_need_the_allow_list_in_both_modes() {
        let app = |auth: HttpAuth| {
            Router::new()
                .route("/v1/wiki", get(|| async { "read" }))
                .layer(axum::middleware::from_fn_with_state(auth, enforce_auth))
        };
        let token = || HttpAuth::from_tokens(Some(READ), None, None, None).unwrap();
        let status = async |app: Router, origin: &str, bearer: bool| {
            let mut builder = Request::builder()
                .uri("/v1/wiki")
                .header(header::HOST, "127.0.0.1:7432")
                .header(header::ORIGIN, origin);
            if bearer {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {READ}"));
            }
            let response = app.oneshot(builder.body(Body::empty()).unwrap()).await;
            let response = response.unwrap();
            (
                response.status().as_u16(),
                response
                    .headers()
                    .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
            )
        };
        // A valid token does not make an arbitrary page a permitted caller.
        for origin in [
            "http://localhost:9999",
            "http://127.0.0.1:3000",
            "https://example.com",
            "null",
        ] {
            assert_eq!(status(app(token()), origin, true).await, (403, false));
        }
        assert_eq!(
            status(app(token()), "http://127.0.0.1:5174", true).await,
            (200, true)
        );
        // An explicit list replaces the default, with or without tokens.
        let listed = Some("https://ui.example.com/, http://localhost:9999");
        assert_eq!(
            status(
                app(token().with_allowed_origins(listed)),
                "http://localhost:9999",
                true
            )
            .await,
            (200, true)
        );
        assert_eq!(
            status(
                app(token().with_allowed_origins(listed)),
                "http://127.0.0.1:5174",
                true
            )
            .await,
            (403, false)
        );
        let local = HttpAuth::local_for_tests().with_allowed_origins(listed);
        assert_eq!(
            status(app(local.clone()), "https://ui.example.com", false).await,
            (200, true)
        );
        assert_eq!(
            status(app(local), "http://127.0.0.1:5174", false).await,
            (403, false)
        );
    }

    #[tokio::test]
    async fn post_without_a_body_needs_json_content_type_or_authorization() {
        let app = |auth: HttpAuth| {
            Router::new()
                .route(
                    "/v1/operations/checkpoint",
                    axum::routing::post(|| async { "admin" }),
                )
                .layer(axum::middleware::from_fn_with_state(auth, enforce_auth))
        };
        for (content_type, authorization, expected) in [
            (None, None, 415),
            (Some("text/plain"), None, 415),
            (Some("application/x-www-form-urlencoded"), None, 415),
            (Some("application/json"), None, 200),
            (Some("application/json; charset=utf-8"), None, 200),
            (None, Some("Bearer anything"), 200),
        ] {
            let mut builder = Request::builder()
                .method("POST")
                .uri("/v1/operations/checkpoint")
                .header(header::HOST, "127.0.0.1:7432");
            if let Some(content_type) = content_type {
                builder = builder.header(header::CONTENT_TYPE, content_type);
            }
            if let Some(authorization) = authorization {
                builder = builder.header(header::AUTHORIZATION, authorization);
            }
            let response = app(HttpAuth::local_for_tests())
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                response.status().as_u16(),
                expected,
                "{content_type:?} {authorization:?}"
            );
        }
    }

    #[tokio::test]
    async fn duplicate_non_utf8_and_scheme_mismatched_origin_or_duplicate_host_are_rejected() {
        let ok_app = || {
            axum::Router::new()
                .route(
                    "/v1/operations/checkpoint",
                    axum::routing::post(|| async { "ok" }),
                )
                .layer(axum::middleware::from_fn_with_state(
                    HttpAuth::local_for_tests(),
                    enforce_auth,
                ))
        };

        // Duplicate Origin headers must be rejected with 403 ORIGIN_FORBIDDEN.
        let dup_origin = Request::builder()
            .method("POST")
            .uri("/v1/operations/checkpoint")
            .header(header::HOST, "127.0.0.1:7432")
            .header(header::ORIGIN, "http://127.0.0.1:7432")
            .header(header::ORIGIN, "https://evil.example")
            .body(Body::empty())
            .unwrap();
        let resp = ok_app().oneshot(dup_origin).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // Non-UTF8 Origin header must not silently bypass Origin check.
        let bad_utf8 = Request::builder()
            .method("POST")
            .uri("/v1/operations/checkpoint")
            .header(header::HOST, "127.0.0.1:7432")
            .header(
                header::ORIGIN,
                axum::http::HeaderValue::from_bytes(b"http://127.0.0.1:\xff").unwrap(),
            )
            .body(Body::empty())
            .unwrap();
        let resp = ok_app().oneshot(bad_utf8).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // `https://` Origin must not match an `http://` request as same-origin.
        let scheme_mismatch = Request::builder()
            .method("POST")
            .uri("/v1/operations/checkpoint")
            .header(header::HOST, "127.0.0.1:7432")
            .header(header::ORIGIN, "https://127.0.0.1:7432")
            .body(Body::empty())
            .unwrap();
        let resp = ok_app().oneshot(scheme_mismatch).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn every_catalogued_route_has_an_explicit_role() {
        let unclassified: Vec<String> = crate::http_api::ops::PRODUCT_ROUTES
            .iter()
            .chain([("POST", "/v1/wiki")].iter())
            .filter_map(|(method, pattern)| {
                let method = Method::from_bytes(method.as_bytes()).unwrap();
                let path = pattern.replace("{id}", "x");
                classified_http_role(&method, &path)
                    .is_none()
                    .then(|| format!("{method} {pattern}"))
            })
            .collect();
        assert!(
            unclassified.is_empty(),
            "classify these routes in http_api/auth.rs: {unclassified:?}"
        );
    }

    /// Every `.route("path", get(..).post(..))` in the HTTP API sources, as
    /// `(METHOD, path)`. The catalog in `ops::PRODUCT_ROUTES` is written by
    /// hand and has missed routes; the declarations cannot.
    fn declared_routes() -> Vec<(String, String)> {
        fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("read http_api sources") {
                let path = entry.expect("source entry").path();
                if path.is_dir() {
                    sources(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/http_api"),
            &mut files,
        );
        let mut routes = Vec::new();
        for file in files {
            let text = std::fs::read_to_string(&file).expect("read source");
            let mut rest = text.as_str();
            while let Some(at) = rest.find(".route(") {
                rest = &rest[at + ".route(".len()..];
                let Some(path) = rest
                    .trim_start()
                    .strip_prefix('"')
                    .and_then(|tail| tail.split_once('"'))
                    .map(|(path, _)| path)
                    // Not a route: this function's own string literals.
                    .filter(|path| path.starts_with('/') && !path.contains(char::is_whitespace))
                else {
                    continue;
                };
                // The call's argument list ends at its matching parenthesis.
                let mut depth = 1usize;
                let end = rest
                    .char_indices()
                    .find(|(_, c)| {
                        match c {
                            '(' => depth += 1,
                            ')' => depth -= 1,
                            _ => {}
                        }
                        depth == 0
                    })
                    .map_or(rest.len(), |(index, _)| index);
                let handlers = &rest[..end];
                for method in ["get", "post", "put", "delete", "patch"] {
                    let called = |prefix: &str| handlers.contains(&format!("{prefix}{method}("));
                    if called(" ") || called(".") || called("::") || called("\n") {
                        routes.push((method.to_uppercase(), path.to_string()));
                    }
                }
            }
        }
        routes.sort();
        routes.dedup();
        routes
    }

    #[test]
    fn every_declared_route_has_an_explicit_role() {
        let routes = declared_routes();
        // The walk must see the real API, not an empty directory.
        assert!(routes.len() > 80, "{} routes found", routes.len());
        for known in [
            ("GET", "/health"),
            ("PUT", "/v1/wiki"),
            ("DELETE", "/v1/jobs/{id}"),
        ] {
            assert!(
                routes.contains(&(known.0.to_string(), known.1.to_string())),
                "{known:?} not found by the source walk"
            );
        }
        let unclassified: Vec<String> = routes
            .iter()
            .filter_map(|(method, pattern)| {
                let parsed = Method::from_bytes(method.as_bytes()).unwrap();
                let path = pattern.replace("{id}", "x");
                classified_http_role(&parsed, &path)
                    .is_none()
                    .then(|| format!("{method} {pattern}"))
            })
            .collect();
        assert!(
            unclassified.is_empty(),
            "classify these routes in http_api/auth.rs: {unclassified:?}"
        );
    }

    #[test]
    fn ingest_url_resources_and_reembed_status_do_not_need_admin() {
        assert_eq!(
            required_http_role(&Method::POST, "/v1/ingest/url"),
            AccessRole::Write
        );
        for path in ["/v1/resources", "/v1/reembed-status"] {
            assert_eq!(required_http_role(&Method::GET, path), AccessRole::Read);
        }
    }

    #[test]
    fn route_patterns_match_one_segment_per_id() {
        assert!(route_matches(
            "/v1/jobs/{id}/requeue",
            "/v1/jobs/abc/requeue"
        ));
        assert!(!route_matches("/v1/jobs/{id}/requeue", "/v1/jobs//requeue"));
        assert!(!route_matches("/v1/jobs/{id}", "/v1/jobs/a/b"));
    }

    const READ: &str = "read-credential-for-tests-000000000";
    const WRITE: &str = "write-credential-for-tests-00000000";
    const SYNC: &str = "sync-credential-for-tests-000000000";
    const ADMIN: &str = "admin-credential-for-tests-00000000";

    #[test]
    fn remote_bind_requires_credentials_and_distinct_valid_secrets() {
        let local = HttpAuth::from_tokens(None, None, None, None).unwrap();
        assert!(
            local
                .validate_bind("127.0.0.1:7432".parse().unwrap())
                .is_ok()
        );
        assert!(
            local
                .validate_bind("0.0.0.0:7432".parse().unwrap())
                .is_err()
        );
        assert!(
            HttpAuth::from_tokens(Some(READ), None, None, None)
                .unwrap()
                .validate_bind("[::]:7432".parse().unwrap())
                .is_ok()
        );
        assert!(
            HttpAuth::from_tokens(None, None, Some(SYNC), None)
                .unwrap()
                .validate_bind("[::]:7432".parse().unwrap())
                .is_ok()
        );
        assert!(HttpAuth::from_tokens(Some(READ), Some(READ), None, None).is_err());
        assert!(HttpAuth::from_tokens(None, None, Some(READ), Some(READ)).is_err());
        assert!(HttpAuth::from_tokens(None, None, None, Some("secret")).is_err());
    }

    #[test]
    fn posture_names_roles_without_revealing_credentials() {
        let trusted = HttpAuth::from_tokens(None, None, None, None)
            .unwrap()
            .posture();
        assert!(!trusted.tokens_required);
        assert!(trusted.roles_configured.is_empty());

        let posture = HttpAuth::from_tokens(Some(READ), None, Some(SYNC), Some(ADMIN))
            .unwrap()
            .posture();
        assert!(posture.tokens_required);
        assert_eq!(
            posture.roles_configured,
            vec![
                "RAG_HTTP_READ_TOKEN",
                "RAG_HTTP_SYNC_TOKEN",
                "RAG_HTTP_ADMIN_TOKEN",
            ]
        );
        let rendered = serde_json::to_string(&posture).unwrap();
        for secret in [READ, SYNC, ADMIN] {
            assert!(!rendered.contains(secret), "{rendered}");
        }
    }

    #[test]
    fn proposal_routes_require_read_or_write_roles() {
        assert_eq!(
            required_http_role(&Method::GET, "/v1/wiki-proposals"),
            AccessRole::Read
        );
        assert_eq!(
            required_http_role(&Method::POST, "/v1/wiki-proposals"),
            AccessRole::Write
        );
        assert_eq!(
            required_http_role(&Method::GET, "/v1/wiki-review"),
            AccessRole::Read
        );
    }

    #[test]
    fn knowledge_and_feedback_roles_are_explicit() {
        for path in [
            "/v1/eval/feedback",
            "/v1/eval/runs",
            "/v1/eval/labels",
            "/v1/eval/traces",
            "/v1/eval/prompts",
            "/v1/eval/export",
            "/v1/knowledge",
            "/v1/knowledge/views",
        ] {
            assert_eq!(required_http_role(&Method::GET, path), AccessRole::Read);
        }
        for path in [
            "/v1/eval/feedback",
            "/v1/eval/feedback/run",
            "/v1/eval/runs/compare",
            "/v1/eval/labels",
            "/v1/eval/labels/claim",
            "/v1/eval/traces",
            "/v1/eval/judge",
            "/v1/eval/online",
            "/v1/eval/replay",
            "/v1/eval/prompts",
            "/v1/knowledge/views",
        ] {
            assert_eq!(required_http_role(&Method::POST, path), AccessRole::Write);
        }
        assert_eq!(
            required_http_role(&Method::PUT, "/v1/eval/labels/abc"),
            AccessRole::Write
        );
        assert_eq!(
            required_http_role(&Method::PUT, "/v1/knowledge"),
            AccessRole::Write
        );
    }

    #[tokio::test]
    async fn authentication_and_roles_precede_handlers_and_never_echo_credentials() {
        let auth = HttpAuth::from_tokens(Some(READ), Some(WRITE), Some(SYNC), Some(ADMIN)).unwrap();
        let app = Router::new()
            .route(
                "/v1/wiki",
                get(|| async { "read" })
                    .put(|| async { "write" })
                    .post(|| async { "create" }),
            )
            .route("/v1/search", axum::routing::post(|| async { "search" }))
            .route("/v1/sync/status", get(|| async { "sync_status" }))
            .route(
                "/v1/sync/register",
                axum::routing::post(|| async { "sync_register" }),
            )
            .route(
                "/v1/sync/push",
                axum::routing::post(|| async { "sync_push" }),
            )
            .route("/v1/sync/pull", get(|| async { "sync_pull" }))
            .route("/v1/sync/ack", axum::routing::post(|| async { "sync_ack" }))
            .route(
                "/v1/operations/checkpoint",
                axum::routing::post(|| async { "admin" }),
            )
            .route("/mcp", axum::routing::post(|| async { "mcp" }))
            .layer(axum::middleware::from_fn_with_state(auth, enforce_auth));
        for (method, path, token, expected) in [
            ("GET", "/v1/wiki", None, 401),
            ("GET", "/v1/wiki", Some("bad-token"), 401),
            ("GET", "/v1/wiki", Some(READ), 200),
            ("PUT", "/v1/wiki", Some(READ), 403),
            ("PUT", "/v1/wiki", Some(WRITE), 200),
            ("POST", "/v1/wiki", Some(READ), 403),
            ("POST", "/v1/wiki", Some(WRITE), 200),
            ("POST", "/v1/operations/checkpoint", Some(WRITE), 403),
            ("POST", "/v1/operations/checkpoint", Some(SYNC), 403),
            ("POST", "/v1/operations/checkpoint", Some(ADMIN), 200),
            ("GET", "/v1/sync/status", Some(READ), 200),
            ("GET", "/v1/sync/status", Some(SYNC), 200),
            ("POST", "/v1/sync/register", Some(WRITE), 403),
            ("POST", "/v1/sync/register", Some(SYNC), 200),
            ("POST", "/v1/sync/push", Some(WRITE), 403),
            ("POST", "/v1/sync/push", Some(SYNC), 200),
            ("GET", "/v1/sync/pull", Some(READ), 403),
            ("GET", "/v1/sync/pull", Some(SYNC), 200),
            ("GET", "/v1/sync/pull", Some(ADMIN), 200),
            ("POST", "/v1/sync/ack", Some(WRITE), 403),
            ("POST", "/v1/sync/ack", Some(SYNC), 200),
            ("GET", "/v1/wiki", Some(SYNC), 403),
            ("POST", "/v1/search", Some(SYNC), 403),
            ("PUT", "/v1/wiki", Some(SYNC), 403),
            ("POST", "/mcp", Some(SYNC), 403),
        ] {
            let mut builder = Request::builder().method(method).uri(path);
            if let Some(token) = token {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            let response = app
                .clone()
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), expected, "{method} {path}");
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body = String::from_utf8_lossy(&bytes);
            for secret in [READ, WRITE, SYNC, ADMIN, "bad-token"] {
                assert!(!body.contains(secret));
            }
        }
    }

    #[tokio::test]
    async fn real_mcp_dispatch_checks_roles_before_schema_seed_or_wiki_write() {
        use crate::Config;
        use std::sync::Arc;
        let root = tempfile::tempdir().unwrap();
        let config = Config {
            db_path: root.path().join("auth.duckdb"),
            embedding_dims: 32,
            ..Config::for_tests()
        };
        let store = crate::testkit::open_test_store(&config.db_path).unwrap();
        let embedder = crate::embeddings::build_provider(&config).unwrap();
        let mcp = crate::mcp::mcp_http_service_for(
            crate::context::AppContext::new(store.clone(), embedder.clone(), config.clone()),
            tokio_util::sync::CancellationToken::new(),
        );
        let api = super::super::api_router(super::super::HttpState::from_context(
            crate::context::AppContext::with_store(Arc::new(store.clone()), embedder, config),
            true,
        ));
        let app = super::super::authenticated_gateway_layers(
            api.nest_service("/mcp", mcp),
            vec!["localhost".into()],
            HttpAuth::from_tokens(Some(READ), Some(WRITE), Some(SYNC), Some(ADMIN)).unwrap(),
        );
        for (method, params, token, denied) in [
            (
                "tools/call",
                serde_json::json!({"name":"get_schema","arguments":{}}),
                READ,
                true,
            ),
            (
                "tools/call",
                serde_json::json!({"name":"write_wiki_page","arguments":{"slug":"auth-page","title":"Auth page","content":"content"}}),
                READ,
                true,
            ),
            ("tools/list", serde_json::json!({}), READ, false),
            (
                "tools/call",
                serde_json::json!({"name":"write_wiki_page","arguments":{"slug":"auth-page","title":"Auth page","content":"content"}}),
                WRITE,
                false,
            ),
        ] {
            let request = Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("host", "localhost:7432")
                .header("content-type", "application/json")
                .header("accept", "application/json, text/event-stream")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(
                    serde_json::json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
                        .to_string(),
                ))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
            let body = String::from_utf8_lossy(&bytes);
            assert_eq!(body.contains("FORBIDDEN"), denied, "{body}");
            if denied {
                assert_eq!(store.maintenance().stats().unwrap().0, 0);
            }
            if method == "tools/list" {
                assert!(!body.contains("write_wiki_page"));
                assert!(body.contains("search"));
            }
        }
        assert!(
            store
                .documents()
                .find_by_uri("wiki://auth-page")
                .unwrap()
                .is_some()
        );
    }
}

#[cfg(test)]
mod code_navigation_policy_tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;
    #[test]
    fn captured_code_routes_are_explicitly_read_only() {
        for path in [
            "/v1/code/map",
            "/v1/code/source",
            "/v1/code/impact",
            "/v1/code/path",
            "/v1/code/changes",
        ] {
            assert_eq!(
                non_admin_http_role(&Method::GET, path),
                Some(AccessRole::Read)
            );
            assert_eq!(
                non_admin_http_role(&Method::HEAD, path),
                Some(AccessRole::Read)
            );
            assert_ne!(
                non_admin_http_role(&Method::POST, path),
                Some(AccessRole::Read)
            );
        }
    }

    /// The pure role table above does not prove the routes are reachable behind the
    /// listener's bearer layer, so drive the mounted gateway the way the binary does.
    #[tokio::test]
    async fn captured_code_routes_enforce_bearer_roles_through_the_gateway() {
        const READ_TOKEN: &str = "code-read-credential-for-tests-0000";
        let directory = tempfile::tempdir().unwrap();
        let outside = directory.path().join("not-a-repository");
        std::fs::create_dir(&outside).unwrap();
        let config = crate::config::Config {
            db_path: directory.path().join("code-auth.lin"),
            ingest_roots: vec![directory.path().to_path_buf()],
            ..Default::default()
        };
        let store = std::sync::Arc::new(crate::testkit::open_test_store(&config.db_path).unwrap());
        store
            .upsert_document(&crate::models::Document {
                id: "demo".into(),
                uri: "file:///demo.rs".into(),
                source_file: Some("/demo.rs".into()),
                content: "pub fn start(){leaf();}\nfn leaf(){}".into(),
                wing: Some("demo".into()),
                ..Default::default()
            })
            .unwrap();
        crate::code_index::CodeIndex::new(&store)
            .index_code()
            .unwrap();
        let auth = HttpAuth::from_tokens(Some(READ_TOKEN), None, None, None).unwrap();
        let state = crate::http_api::HttpState::from_context(
            crate::context::AppContext {
                store,
                config: std::sync::Arc::new(config.clone()),
                embedder: crate::embeddings::build_provider(&config).unwrap(),
                llm: None,
            },
            false,
        )
        .with_auth_posture(auth.posture());
        let app = crate::http_api::authenticated_gateway_layers(
            crate::http_api::api_router(state),
            crate::config::configured_http_allowed_hosts(&config, None),
            auth,
        );
        async fn status(
            app: &axum::Router,
            method: &Method,
            uri: &str,
            token: Option<&str>,
        ) -> StatusCode {
            let mut builder = Request::builder()
                .method(method.clone())
                .uri(uri)
                .header(header::HOST, "127.0.0.1:7432");
            if let Some(token) = token {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            app.clone()
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap()
                .status()
        }
        for uri in [
            "/v1/code/map?project=demo",
            "/v1/code/source?project=demo&symbol=leaf&max_chars=1000",
            "/v1/code/impact?project=demo&symbol=leaf",
            "/v1/code/path?project=demo&from=start&to=leaf",
        ] {
            assert_eq!(
                status(&app, &Method::GET, uri, None).await,
                StatusCode::UNAUTHORIZED,
                "unauthenticated GET {uri} reached a code route"
            );
            assert_eq!(
                status(&app, &Method::GET, uri, Some(READ_TOKEN)).await,
                StatusCode::OK,
                "read token rejected on {uri}"
            );
            assert_eq!(
                status(&app, &Method::POST, uri, Some(READ_TOKEN)).await,
                StatusCode::FORBIDDEN,
                "read token mutated {uri}"
            );
        }
        // The Git route is Read-classified too, but its own allowlist and repository
        // checks live in the handler, so only the auth-layer decisions are asserted here.
        let changes = format!(
            "/v1/code/changes?repository={}&scope=working_tree",
            outside.display()
        );
        assert_eq!(
            status(&app, &Method::GET, &changes, None).await,
            StatusCode::UNAUTHORIZED,
            "unauthenticated GET reached the Git route"
        );
        assert_eq!(
            status(&app, &Method::POST, &changes, Some(READ_TOKEN)).await,
            StatusCode::FORBIDDEN,
            "read token mutated the Git route"
        );
        assert!(
            !matches!(
                status(&app, &Method::GET, &changes, Some(READ_TOKEN)).await,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ),
            "read token was stopped by the auth layer on the Git route"
        );
    }
}
