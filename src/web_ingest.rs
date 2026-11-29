//! Web page ingestion (`ingest_url`): fetch one URL over HTTP(S), extract the
//! main content with the shared readability-lite HTML extractor, and feed it
//! through the standard ingest pipeline (chunking, hashing, dedup, ops_log).
//!
//! Safety policy:
//! - Disabled unless `RAG_INGEST_URL_ALLOW` lists host patterns
//!   (comma-separated; `*.example.com` matches the host and its subdomains).
//! - `http` / `https` only; redirects are bounded and **every** hop must be
//!   allowlisted (a redirect cannot leave the policy, even in passing).
//! - Loopback, link-local and private addresses are refused, both as literal
//!   hosts and after DNS resolution, unless `RAG_INGEST_URL_ALLOW_PRIVATE=true`.
//! - Response bodies are bounded by `RAG_INGEST_URL_MAX_BYTES` (default 10 MiB)
//!   and fetches time out after `RAG_INGEST_URL_TIMEOUT_SECS` (default 30).
//!
//! Non-goal: crawling / sitemaps. One URL per call.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use async_trait::async_trait;

use crate::error::{AppError, Result};

/// One fetched web page, after redirects.
#[derive(Debug, Clone)]
pub struct FetchedPage {
    /// Final URL after redirects (recorded as the document source).
    pub final_url: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// Injectable HTTP fetch boundary so tests can run without a network.
#[async_trait]
pub trait UrlFetcher: Send + Sync {
    async fn fetch(&self, url: &str, max_bytes: usize) -> Result<FetchedPage>;
}

/// Production fetcher: reqwest (rustls), bounded redirects checked hop by hop,
/// streaming byte cap.
pub struct ReqwestFetcher {
    timeout: Duration,
    allow: Vec<String>,
    allow_private: bool,
}

impl ReqwestFetcher {
    pub fn new(timeout_secs: u64, allow: Vec<String>, allow_private: bool) -> Self {
        Self {
            timeout: Duration::from_secs(timeout_secs.max(1)),
            allow,
            allow_private,
        }
    }
}

/// Redirects followed for one fetch.
const MAX_REDIRECTS: usize = 5;

/// A hop or resolved address refused by the `ingest_url` policy.
#[derive(Debug)]
struct HopDenied(String);

impl std::fmt::Display for HopDenied {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for HopDenied {}

/// The policy refusal carried by a failed request, if that is why it failed.
fn hop_denied(error: &reqwest::Error) -> Option<&HopDenied> {
    let mut source = std::error::Error::source(error);
    while let Some(inner) = source {
        if let Some(denied) = inner.downcast_ref::<HopDenied>() {
            return Some(denied);
        }
        source = inner.source();
    }
    None
}

/// True for addresses on the public internet: not loopback, link-local,
/// private, unique-local, unspecified, broadcast or multicast.
pub fn ip_is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [first, second, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || first == 0
                // Carrier-grade NAT, 100.64.0.0/10.
                || (first == 100 && (64..128).contains(&second)))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return ip_is_public(IpAddr::V4(v4));
            }
            let head = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // Link-local fe80::/10 and unique-local fc00::/7.
                || (head & 0xffc0) == 0xfe80
                || (head & 0xfe00) == 0xfc00)
        }
    }
}

/// Policy for one URL the fetch is about to contact (the first or a redirect).
fn check_hop(url: &reqwest::Url, allow: &[String], allow_private: bool) -> Result<()> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(AppError::forbidden(format!(
            "ingest_url redirect target uses unsupported scheme '{}'",
            url.scheme()
        )));
    }
    let host = url
        .host_str()
        .map(|host| host.trim_end_matches('.').to_ascii_lowercase())
        .filter(|host| !host.is_empty())
        .ok_or_else(|| AppError::config(format!("ingest_url url '{url}' has no host")))?;
    let literal = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .ok();
    ensure_host_allowed(allow, &host)?;
    if let Some(ip) = literal.filter(|ip| !allow_private && !ip_is_public(*ip)) {
        return Err(private_address_error(&host, ip));
    }
    Ok(())
}

fn private_address_error(host: &str, ip: IpAddr) -> AppError {
    AppError::forbidden(format!(
        "ingest_url host '{host}' is at {ip}, a loopback, link-local or private address; \
         set RAG_INGEST_URL_ALLOW_PRIVATE=true to allow it"
    ))
}

/// Resolver that refuses a name when any of its addresses is not public, so the
/// address that was checked is the address that gets connected.
struct PublicOnlyResolver;

impl reqwest::dns::Resolve for PublicOnlyResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addresses: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if let Some(private) = addresses.iter().find(|address| !ip_is_public(address.ip())) {
                let denied = private_address_error(name.as_str(), private.ip());
                return Err(Box::new(HopDenied(denied.to_string())) as _);
            }
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[async_trait]
impl UrlFetcher for ReqwestFetcher {
    async fn fetch(&self, url: &str, max_bytes: usize) -> Result<FetchedPage> {
        let first = reqwest::Url::parse(url).map_err(|error| {
            AppError::config(format!("ingest_url invalid url '{url}': {error}"))
        })?;
        check_hop(&first, &self.allow, self.allow_private)?;
        let (allow, allow_private) = (self.allow.clone(), self.allow_private);
        let mut builder = reqwest::Client::builder()
            .timeout(self.timeout)
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() > MAX_REDIRECTS {
                    return attempt.error("too many redirects");
                }
                match check_hop(attempt.url(), &allow, allow_private) {
                    Ok(()) => attempt.follow(),
                    Err(error) => attempt.error(HopDenied(error.to_string())),
                }
            }))
            .user_agent(concat!(
                "rag-mcp/",
                env!("CARGO_PKG_VERSION"),
                " ingest_url"
            ));
        if !self.allow_private {
            builder = builder.dns_resolver(std::sync::Arc::new(PublicOnlyResolver));
        }
        // Tests talk to a loopback server; an ambient proxy must not sit in between.
        #[cfg(test)]
        let builder = builder.no_proxy();
        let client = builder
            .build()
            .map_err(|error| AppError::config(format!("ingest_url http client: {error}")))?;
        let mut response =
            client
                .get(first)
                .send()
                .await
                .map_err(|error| match hop_denied(&error) {
                    Some(denied) => AppError::forbidden(denied.to_string()),
                    None => AppError::config(format!("ingest_url fetch failed for {url}: {error}")),
                })?;
        let status = response.status().as_u16();
        let final_url = response.url().to_string();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.split(';').next().unwrap_or(value).trim().to_string());
        if !response.status().is_success() {
            return Err(AppError::config(format!(
                "ingest_url got HTTP {status} for {url} (final: {final_url})"
            )));
        }
        if let Some(length) = response.content_length() {
            if length > max_bytes as u64 {
                return Err(AppError::config(format!(
                    "ingest_url response for {final_url} declares {length} bytes, above the {max_bytes} byte cap"
                )));
            }
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| {
            AppError::config(format!("ingest_url read failed for {final_url}: {error}"))
        })? {
            if body.len() + chunk.len() > max_bytes {
                return Err(AppError::config(format!(
                    "ingest_url response for {final_url} exceeds the {max_bytes} byte cap"
                )));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(FetchedPage {
            final_url,
            status,
            content_type,
            body,
        })
    }
}

/// Parsed + policy-checked target URL.
#[derive(Debug, Clone)]
pub struct CheckedUrl {
    pub url: reqwest::Url,
    pub host: String,
}

/// Validate scheme and host allowlist. `allow` empty = feature disabled.
pub fn check_url(raw: &str, allow: &[String]) -> Result<CheckedUrl> {
    if allow.is_empty() {
        return Err(AppError::forbidden(
            "ingest_url is disabled: set RAG_INGEST_URL_ALLOW to a comma-separated host allowlist (e.g. 'docs.rs,*.example.com')",
        ));
    }
    let url = reqwest::Url::parse(raw.trim())
        .map_err(|error| AppError::config(format!("ingest_url invalid url '{raw}': {error}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(AppError::forbidden(format!(
            "ingest_url only supports http/https URLs (got scheme '{}')",
            url.scheme()
        )));
    }
    let host = url
        .host_str()
        .map(|host| host.trim_end_matches('.').to_ascii_lowercase())
        .filter(|host| !host.is_empty())
        .ok_or_else(|| AppError::config(format!("ingest_url url '{raw}' has no host")))?;
    ensure_host_allowed(allow, &host)?;
    Ok(CheckedUrl { url, host })
}

/// Re-check the allowlist against the final (post-redirect) URL.
pub fn check_final_url(final_url: &str, allow: &[String]) -> Result<CheckedUrl> {
    let parsed = reqwest::Url::parse(final_url).map_err(|error| {
        AppError::config(format!(
            "ingest_url invalid final url '{final_url}': {error}"
        ))
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::forbidden(format!(
            "ingest_url redirect target uses unsupported scheme '{}'",
            parsed.scheme()
        )));
    }
    let host = parsed
        .host_str()
        .map(|host| host.trim_end_matches('.').to_ascii_lowercase())
        .ok_or_else(|| {
            AppError::config(format!("ingest_url final url '{final_url}' has no host"))
        })?;
    ensure_host_allowed(allow, &host)?;
    Ok(CheckedUrl { url: parsed, host })
}

fn ensure_host_allowed(allow: &[String], host: &str) -> Result<()> {
    if host_allowed(allow, host) {
        return Ok(());
    }
    Err(AppError::forbidden(format!(
        "ingest_url host '{host}' is not in RAG_INGEST_URL_ALLOW"
    )))
}

/// Host-pattern match: exact host, or `*.suffix` matching the suffix host and
/// any subdomain. Matching is case-insensitive and ignores a trailing dot.
pub fn host_allowed(allow: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    allow.iter().any(|pattern| {
        let pattern = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
        if let Some(suffix) = pattern.strip_prefix("*.") {
            host == suffix || host.ends_with(&format!(".{suffix}"))
        } else {
            host == pattern
        }
    })
}

/// Page body classification for extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    Html,
    Text,
}

/// Decide extraction from the content type; refuse anything but text.
pub fn classify_content_type(content_type: Option<&str>, final_url: &str) -> Result<PageKind> {
    let Some(raw) = content_type else {
        // Missing content type: sniff the extension, default to HTML for pages.
        return Ok(
            if final_url.ends_with(".txt") || final_url.ends_with(".md") {
                PageKind::Text
            } else {
                PageKind::Html
            },
        );
    };
    let mime = raw
        .split(';')
        .next()
        .unwrap_or(raw)
        .trim()
        .to_ascii_lowercase();
    if mime == "text/html" || mime == "application/xhtml+xml" {
        return Ok(PageKind::Html);
    }
    if mime.starts_with("text/") || mime == "application/json" || mime == "application/xml" {
        return Ok(PageKind::Text);
    }
    Err(AppError::config(format!(
        "ingest_url unsupported content type '{mime}' for {final_url} (only HTML and text are ingested)"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow(patterns: &[&str]) -> Vec<String> {
        patterns.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn allowlist_matches_exact_and_wildcard_hosts() {
        let patterns = allow(&["docs.rs", "*.example.com"]);
        assert!(host_allowed(&patterns, "docs.rs"));
        assert!(host_allowed(&patterns, "example.com"));
        assert!(host_allowed(&patterns, "Sub.Example.COM"));
        assert!(!host_allowed(&patterns, "notexample.com"));
        assert!(!host_allowed(&patterns, "evil-example.com"));
        assert!(!host_allowed(&patterns, "docs.rs.evil.com"));
    }

    #[test]
    fn check_url_disabled_without_allowlist() {
        let error = check_url("https://docs.rs/anyhow", &[]).expect_err("disabled");
        assert!(error.to_string().contains("ingest_url is disabled"));
    }

    #[test]
    fn check_url_refuses_non_http_schemes_and_unknown_hosts() {
        let patterns = allow(&["docs.rs"]);
        let error = check_url("file:///etc/passwd", &patterns).expect_err("scheme");
        assert!(error.to_string().contains("http/https"));
        let error = check_url("ftp://docs.rs/x", &patterns).expect_err("scheme");
        assert!(error.to_string().contains("http/https"));
        let error = check_url("https://evil.com/x", &patterns).expect_err("host");
        assert!(error.to_string().contains("not in RAG_INGEST_URL_ALLOW"));
        assert!(check_url("https://docs.rs/anyhow", &patterns).is_ok());
    }

    #[test]
    fn check_final_url_catches_redirect_escape() {
        let patterns = allow(&["docs.rs"]);
        assert!(check_final_url("https://docs.rs/anyhow", &patterns).is_ok());
        let error = check_final_url("https://evil.com/stolen", &patterns).expect_err("escape");
        assert!(error.to_string().contains("not in RAG_INGEST_URL_ALLOW"));
    }

    /// Loopback HTTP server: `/hop` redirects to `hop_target`, `/back` to
    /// `/final` on 127.0.0.1, everything else answers 200.
    async fn redirecting_server(hop_host: &'static str) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buffer = [0u8; 1024];
                    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                        match socket.read(&mut buffer).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => request.extend_from_slice(&buffer[..read]),
                        }
                    }
                    let request = String::from_utf8_lossy(&request).into_owned();
                    let path = request.split_whitespace().nth(1).unwrap_or("/");
                    let location = match path {
                        "/hop" => Some(format!("http://{hop_host}:{port}/back")),
                        "/back" => Some(format!("http://127.0.0.1:{port}/final")),
                        _ => None,
                    };
                    let response = match location {
                        Some(location) => format!(
                            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        ),
                        None => "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string(),
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn every_redirect_hop_must_be_allowlisted() {
        // 127.0.0.1 -> localhost -> 127.0.0.1: first and last host are allowed,
        // the hop in between is not.
        let port = redirecting_server("localhost").await;
        let fetcher = ReqwestFetcher::new(5, allow(&["127.0.0.1"]), true);
        let page = fetcher
            .fetch(&format!("http://127.0.0.1:{port}/final"), 1024)
            .await
            .expect("direct fetch of an allowed host");
        assert_eq!(page.body, b"ok");
        let error = fetcher
            .fetch(&format!("http://127.0.0.1:{port}/hop"), 1024)
            .await
            .expect_err("a hop outside the allowlist");
        assert!(
            matches!(error, AppError::Forbidden(_))
                && error.to_string().contains("'localhost' is not in"),
            "{error}"
        );
        // The same chain is followed when every hop is allowed.
        let fetcher = ReqwestFetcher::new(5, allow(&["127.0.0.1", "localhost"]), true);
        let page = fetcher
            .fetch(&format!("http://127.0.0.1:{port}/hop"), 1024)
            .await
            .expect("all hops allowed");
        assert!(page.final_url.ends_with("/final"), "{}", page.final_url);
    }

    #[tokio::test]
    async fn private_addresses_are_refused_unless_allowed() {
        let port = redirecting_server("localhost").await;
        let fetcher = ReqwestFetcher::new(5, allow(&["127.0.0.1", "localhost"]), false);
        // A literal loopback address, and a name that resolves to one.
        for host in ["127.0.0.1", "localhost"] {
            let error = fetcher
                .fetch(&format!("http://{host}:{port}/final"), 1024)
                .await
                .expect_err("loopback target");
            assert!(
                matches!(error, AppError::Forbidden(_))
                    && error.to_string().contains("RAG_INGEST_URL_ALLOW_PRIVATE"),
                "{host}: {error}"
            );
        }
    }

    #[test]
    fn public_address_classification() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "::ffff:10.0.0.1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!ip_is_public(private.parse().unwrap()), "{private}");
        }
        for public in [
            "93.184.216.34",
            "172.32.0.1",
            "100.128.0.1",
            "2606:4700::1111",
        ] {
            assert!(ip_is_public(public.parse().unwrap()), "{public}");
        }
    }

    #[test]
    fn classify_content_types() {
        assert_eq!(
            classify_content_type(Some("text/html; charset=utf-8"), "https://a/").unwrap(),
            PageKind::Html
        );
        assert_eq!(
            classify_content_type(Some("text/plain"), "https://a/").unwrap(),
            PageKind::Text
        );
        assert_eq!(
            classify_content_type(None, "https://a/notes.txt").unwrap(),
            PageKind::Text
        );
        assert!(classify_content_type(Some("application/pdf"), "https://a/x.pdf").is_err());
    }
}
