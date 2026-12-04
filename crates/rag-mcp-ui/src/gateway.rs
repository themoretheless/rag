//! HTTP transport boundary for the native UI.

use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Delete,
    Get,
    Post,
    Put,
}

#[derive(Debug, Clone)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub body: Option<String>,
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

impl Response {
    /// True for 2xx HTTP status codes.
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

const TRANSPORT_TIMEOUT_MESSAGE: &str = "RAG gateway did not respond in time";
const TRANSPORT_CONNECT_MESSAGE: &str = "Could not connect to the RAG gateway";
const TRANSPORT_FAILURE_MESSAGE: &str = "RAG gateway request failed";

/// Execute one gateway request and normalize every transport failure before it
/// can reach product UI. This also keeps injected/test transports on the same
/// safe contract as the reqwest implementation.
pub fn execute_request(client: &dyn GatewayClient, request: Request) -> Result<Response, String> {
    client
        .execute(request)
        .map_err(|error| format_transport_error(&error))
}

/// Percent-encode everything except RFC 3986 unreserved characters
/// (`A-Z a-z 0-9 - _ . ~`); safe for both path segments and query values.
pub fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Production gateway client with a request timeout.
pub fn client(timeout_secs: u64) -> Result<ReqwestGatewayClient, String> {
    ReqwestGatewayClient::new(Duration::from_secs(timeout_secs))
}

/// `base` + `path`, rejecting an empty base URL.
fn join_url(base: &str, path: &str) -> Result<String, String> {
    let base = base.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("http base URL is empty".to_string());
    }
    Ok(format!("{base}/{}", path.trim_start_matches('/')))
}

/// One gateway endpoint: an injected transport plus the base URL every request
/// is joined onto. All product HTTP loaders go through this type so status
/// handling and JSON decoding have a single implementation.
#[derive(Clone, Copy)]
pub struct GatewayApi<'a> {
    client: &'a dyn GatewayClient,
    base: &'a str,
}

impl<'a> GatewayApi<'a> {
    /// Bind a transport to a base URL (whitespace and trailing `/` are ignored).
    pub fn new(client: &'a dyn GatewayClient, base: &'a str) -> Self {
        Self {
            client,
            base: base.trim().trim_end_matches('/'),
        }
    }

    /// Normalized base URL.
    pub fn base(&self) -> &'a str {
        self.base
    }

    /// Send one request and return the raw response (any HTTP status).
    pub fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
        headers: Vec<(String, String)>,
    ) -> Result<Response, String> {
        execute_request(
            self.client,
            Request {
                method,
                url: join_url(self.base, path)?,
                body,
                headers,
            },
        )
    }

    /// `GET path` returning the raw response (any HTTP status).
    pub fn get_response(&self, path: &str) -> Result<Response, String> {
        self.request(Method::Get, path, None, Vec::new())
    }

    /// `GET path` and decode a JSON reply; `context` names the operation in
    /// error messages.
    pub fn get<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        context: &str,
    ) -> Result<T, String> {
        self.send(Method::Get, path, None, context)
    }

    /// Send a request and decode a JSON reply; `context` names the operation in
    /// error messages.
    pub fn send<T: serde::de::DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
        context: &str,
    ) -> Result<T, String> {
        decode_json(self.request(method, path, body, Vec::new())?, context)
    }
}

/// Decode a successful JSON response, or format the HTTP error for `context`.
pub fn decode_json<T: serde::de::DeserializeOwned>(
    response: Response,
    context: &str,
) -> Result<T, String> {
    if !response.is_success() {
        return Err(format_http_error(&response, context));
    }
    serde_json::from_str(&response.body).map_err(|error| format_json_parse_error(context, &error))
}

/// Convert an opaque transport error into a stable, user-facing message.
///
/// Never echo the original value: reqwest errors may contain the HTTP method,
/// full URL, query parameters, or lower-level request diagnostics. Known
/// timeout and connection phrases are classified for non-reqwest transports;
/// unknown values deliberately collapse to a generic message.
pub fn format_transport_error(error: &str) -> String {
    if matches!(
        error,
        TRANSPORT_TIMEOUT_MESSAGE | TRANSPORT_CONNECT_MESSAGE | TRANSPORT_FAILURE_MESSAGE
    ) {
        return error.to_string();
    }

    let normalized = error.to_ascii_lowercase();
    if normalized.contains("timed out")
        || normalized.contains("timeout")
        || normalized.contains("deadline elapsed")
    {
        TRANSPORT_TIMEOUT_MESSAGE.to_string()
    } else if normalized.contains("connection refused")
        || normalized.contains("failed to connect")
        || normalized.contains("connect error")
        || normalized.contains("tcp connect")
        || normalized.contains("dns error")
    {
        TRANSPORT_CONNECT_MESSAGE.to_string()
    } else {
        TRANSPORT_FAILURE_MESSAGE.to_string()
    }
}

/// Format a non-success gateway response for display in the native UI.
///
/// Gateway JSON envelopes can contain internal request metadata and are not
/// useful as a raw blob. Keep the HTTP status and the caller-provided action,
/// extract the stable `code` and human-readable `error`, and fall back to a
/// compact plain-text response when the server did not return JSON.
pub fn format_http_error(response: &Response, context: &str) -> String {
    let context = compact_text(context, 80);
    let prefix = if context.is_empty() {
        format!("HTTP {} request failed", response.status)
    } else {
        format!("HTTP {} · {context}", response.status)
    };

    match error_detail(&response.body) {
        Some(detail) => format!("{prefix}: {detail}"),
        None => prefix,
    }
}

/// Format a malformed successful JSON response without echoing its URL,
/// query string, response body, or an offending JSON value into the UI.
///
/// `serde_json::Error` messages can include input-derived enum values. Only
/// its structural location is safe and still useful for gateway diagnostics.
pub fn format_json_parse_error(context: &str, error: &serde_json::Error) -> String {
    let context = compact_text(context, 80);
    let context = if context.is_empty() {
        "gateway".to_string()
    } else {
        context
    };
    format!(
        "Could not parse {context} response (line {}, column {})",
        error.line(),
        error.column()
    )
}

fn error_detail(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }

    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(value) => json_error_detail(&value)
            .or_else(|| value.as_str().map(|value| compact_text(value, 300)))
            .filter(|value| !value.is_empty())
            .or_else(|| Some("gateway returned an error response".to_string())),
        Err(_) if trimmed.starts_with('{') || trimmed.starts_with('[') => {
            Some("gateway returned a malformed error response".to_string())
        }
        Err(_) => {
            let detail = compact_text(trimmed, 300);
            (!detail.is_empty()).then_some(detail)
        }
    }
}

fn json_error_detail(value: &serde_json::Value) -> Option<String> {
    let code = value
        .get("code")
        .and_then(serde_json::Value::as_str)
        .map(|value| compact_text(value, 80))
        .filter(|value| !value.is_empty());
    let message = value
        .get("error")
        .and_then(serde_json::Value::as_str)
        .or_else(|| value.get("message").and_then(serde_json::Value::as_str))
        .or_else(|| {
            value
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(serde_json::Value::as_str)
        })
        .map(|value| compact_text(value, 300))
        .filter(|value| !value.is_empty());

    match (message, code) {
        (Some(message), Some(code)) if message.eq_ignore_ascii_case(&code) => Some(message),
        (Some(message), Some(code)) => Some(format!("{message} ({code})")),
        (Some(message), None) => Some(message),
        (None, Some(code)) => Some(code),
        (None, None) => None,
    }
}

fn compact_text(value: &str, max_chars: usize) -> String {
    let compact = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = compact.chars();
    let mut result = chars.by_ref().take(max_chars).collect::<String>();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

pub trait GatewayClient {
    fn execute(&self, request: Request) -> Result<Response, String>;
}

pub struct ReqwestGatewayClient {
    client: reqwest::blocking::Client,
}

impl ReqwestGatewayClient {
    /// Build a client with the given timeout, using `RAG_HTTP_TOKEN` as bearer token when set.
    pub fn new(timeout: Duration) -> Result<Self, String> {
        let token = match std::env::var("RAG_HTTP_TOKEN") {
            Ok(token) => Some(token),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err("RAG_HTTP_TOKEN must contain a valid Bearer token".to_string());
            }
        };
        Self::with_token(timeout, token.as_deref())
    }

    fn with_token(timeout: Duration, token: Option<&str>) -> Result<Self, String> {
        let mut headers = reqwest::header::HeaderMap::new();
        if let Some(token) = token.map(str::trim).filter(|token| !token.is_empty()) {
            let base = token.trim_end_matches('=');
            if base.is_empty()
                || !base.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric()
                        || matches!(byte, b'.' | b'_' | b'~' | b'+' | b'/' | b'-')
                })
            {
                return Err("RAG_HTTP_TOKEN must contain a valid Bearer token".to_string());
            }
            let mut value = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|_| "RAG_HTTP_TOKEN must contain a valid Bearer token".to_string())?;
            // reqwest diagnostics must never reveal credentials.
            value.set_sensitive(true);
            headers.insert(reqwest::header::AUTHORIZATION, value);
        }
        reqwest::blocking::Client::builder()
            .connect_timeout(timeout.min(Duration::from_secs(10)))
            .timeout(timeout)
            .default_headers(headers)
            // API routes do not redirect. Never forward credentials to a
            // redirect target, even when it shares the gateway's host.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map(|client| Self { client })
            .map_err(|_| "Could not initialize the RAG gateway connection".to_string())
    }
}

impl GatewayClient for ReqwestGatewayClient {
    fn execute(&self, request: Request) -> Result<Response, String> {
        let mut builder = match request.method {
            Method::Delete => self.client.delete(&request.url),
            Method::Get => self.client.get(&request.url),
            Method::Post => self.client.post(&request.url),
            Method::Put => self.client.put(&request.url),
        };
        for (name, value) in request.headers {
            builder = builder.header(name, value);
        }
        // The gateway refuses a POST that has neither this content type nor a
        // credential, so a body-less POST (checkpoint) names it too.
        if request.body.is_some() || matches!(request.method, Method::Post) {
            builder = builder.header("Content-Type", "application/json");
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder.send().map_err(format_reqwest_transport_error)?;
        let status = response.status().as_u16();
        let body = response.text().map_err(format_reqwest_transport_error)?;
        Ok(Response { status, body })
    }
}

fn format_reqwest_transport_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        TRANSPORT_TIMEOUT_MESSAGE.to_string()
    } else if error.is_connect() {
        TRANSPORT_CONNECT_MESSAGE.to_string()
    } else {
        TRANSPORT_FAILURE_MESSAGE.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture_request(token: Option<&str>, status: u16) -> (String, Response) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(std::time::Instant::now() < deadline, "request timed out");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("could not accept test request: {error}"),
                }
            };
            // Accepted sockets may inherit O_NONBLOCK on BSD/macOS. Wait for
            // headers under the timeout instead of racing the client's write.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|part| part == b"\r\n\r\n") {
                let count = stream.read(&mut buffer).unwrap();
                assert!(count > 0, "request closed before headers");
                request.extend_from_slice(&buffer[..count]);
            }
            write!(stream, "HTTP/1.1 {status} Test\r\nLocation: http://{address}/redirected\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}")
                .unwrap();
            String::from_utf8(request).unwrap()
        });
        let client = ReqwestGatewayClient::with_token(Duration::from_secs(5), token).unwrap();
        let response = client
            .execute(Request {
                method: Method::Get,
                url: format!("http://{address}/health"),
                body: None,
                headers: Vec::new(),
            })
            .unwrap();
        (server.join().unwrap(), response)
    }

    #[test]
    fn bearer_token_is_sent_only_in_the_authorization_header() {
        let (request, response) = capture_request(Some("test-access-token"), 200);
        assert_eq!(response.status, 200);
        assert!(request.starts_with("GET /health HTTP/1.1\r\n"));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer test-access-token\r\n")
        );
        assert_eq!(request.matches("test-access-token").count(), 1);
    }

    #[test]
    fn absent_token_keeps_unauthenticated_loopback_compatible() {
        let (request, response) = capture_request(None, 200);
        assert_eq!(response.status, 200);
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
    }

    #[test]
    fn authenticated_requests_do_not_follow_redirects() {
        let (_, response) = capture_request(Some("test-access-token"), 307);
        assert_eq!(response.status, 307);
    }

    #[test]
    fn token_is_redacted_from_diagnostics_and_configuration_errors() {
        let client =
            ReqwestGatewayClient::with_token(Duration::from_secs(1), Some("test-access-token"))
                .unwrap();
        assert!(!format!("{:?}", client.client).contains("test-access-token"));
        let error = ReqwestGatewayClient::with_token(
            Duration::from_secs(1),
            Some("private-token\r\nInjected: value"),
        )
        .err()
        .unwrap();
        assert!(!error.contains("private-token"));
        assert!(error.contains("RAG_HTTP_TOKEN"));
    }

    #[test]
    fn bearer_token_grammar_accepts_padding_and_rejects_invalid_values() {
        assert!(
            ReqwestGatewayClient::with_token(Duration::from_secs(1), Some(" abc.DEF_012~+/-== "))
                .is_ok()
        );
        for token in ["with space", "a=b", "=", "é", "private#token"] {
            assert!(ReqwestGatewayClient::with_token(Duration::from_secs(1), Some(token)).is_err());
        }
    }

    #[test]
    fn json_error_is_human_readable_without_raw_envelope() {
        let response = Response {
            status: 400,
            body: r#"{"ok":false,"code":"INVALID_QUERY","error":"Query is required","request_id":"private-id"}"#
                .to_string(),
        };

        let formatted = format_http_error(&response, "Search");

        assert_eq!(
            formatted,
            "HTTP 400 · Search: Query is required (INVALID_QUERY)"
        );
        assert!(!formatted.contains("private-id"));
        assert!(!formatted.contains('{'));
    }

    #[test]
    fn json_error_supports_nested_message_and_code_only() {
        let nested = Response {
            status: 409,
            body: r#"{"error":{"message":"Revision changed"},"code":"REVISION_CONFLICT"}"#
                .to_string(),
        };
        let code_only = Response {
            status: 403,
            body: r#"{"code":"RAW_RESTORE_FORBIDDEN","request_id":"private-id"}"#.to_string(),
        };

        assert_eq!(
            format_http_error(&nested, "Wiki save"),
            "HTTP 409 · Wiki save: Revision changed (REVISION_CONFLICT)"
        );
        assert_eq!(
            format_http_error(&code_only, "Revision restore"),
            "HTTP 403 · Revision restore: RAW_RESTORE_FORBIDDEN"
        );
    }

    #[test]
    fn non_json_errors_remain_compact_and_useful() {
        let response = Response {
            status: 503,
            body: "  temporarily\n  unavailable  ".to_string(),
        };

        assert_eq!(
            format_http_error(&response, "Project Home"),
            "HTTP 503 · Project Home: temporarily unavailable"
        );
    }

    #[test]
    fn unknown_json_is_not_exposed_as_a_raw_blob() {
        let response = Response {
            status: 500,
            body: r#"{"debug":"sensitive detail","request_id":"private-id"}"#.to_string(),
        };

        assert_eq!(
            format_http_error(&response, "Library"),
            "HTTP 500 · Library: gateway returned an error response"
        );
    }

    #[test]
    fn raw_reqwest_transport_error_never_exposes_method_or_url() {
        let raw =
            "HTTP Post http://127.0.0.1:7432/v1/search failed: error sending request for url (...)";

        let formatted = format_transport_error(raw);

        assert_eq!(formatted, TRANSPORT_FAILURE_MESSAGE);
        assert!(!formatted.contains("Post"));
        assert!(!formatted.contains("127.0.0.1"));
        assert!(!formatted.contains("/v1/search"));
    }

    #[test]
    fn transport_error_classifies_timeout_and_connection_without_raw_details() {
        assert_eq!(
            format_transport_error(
                "error sending request for url (http://secret.internal/v1/search): operation timed out"
            ),
            TRANSPORT_TIMEOUT_MESSAGE
        );
        assert_eq!(
            format_transport_error("tcp connect error: Connection refused at secret.internal:7432"),
            TRANSPORT_CONNECT_MESSAGE
        );
    }

    struct FailingGateway;

    impl GatewayClient for FailingGateway {
        fn execute(&self, _request: Request) -> Result<Response, String> {
            Err(
                "HTTP Post http://127.0.0.1:7432/v1/search failed: error sending request for url (...)"
                    .to_string(),
            )
        }
    }

    #[test]
    fn request_boundary_sanitizes_injected_transport_errors() {
        let error = execute_request(
            &FailingGateway,
            Request {
                method: Method::Post,
                url: "http://127.0.0.1:7432/v1/search".to_string(),
                body: None,
                headers: Vec::new(),
            },
        )
        .unwrap_err();

        assert_eq!(error, TRANSPORT_FAILURE_MESSAGE);
    }

    #[test]
    fn parse_error_never_exposes_url_query_or_offending_value() {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Expected {
            Safe,
        }
        let error = serde_json::from_str::<Expected>(r#""private-token""#)
            .err()
            .expect("private enum value is rejected");
        let formatted = format_json_parse_error("Project graph", &error);

        assert_eq!(
            formatted,
            "Could not parse Project graph response (line 1, column 15)"
        );
        assert!(!formatted.contains("private-token"));
        assert!(!formatted.contains("http"));
        assert!(!formatted.contains('?'));
    }
}
