use axum::{
    Json, Router,
    body::Body,
    extract::{Query, State},
    http::{HeaderValue, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;

use super::{
    HttpState,
    error::{api_err, api_ok},
};
use crate::app::{MultiGetCommand, PackContextRequest, TraceOptions};
use crate::db::{DEFAULT_CATALOG_PAGE_SIZE, DocumentCatalogFilter, MAX_CATALOG_PAGE_SIZE};
use crate::error::AppError;
use crate::eval::{RetrievalTrace, SpanBuilder, source_versions_json};
use crate::models::SearchHit;
use crate::retrieval::{self, SimilarDocumentsQuery};
use crate::revisions::{RestoreRevisionCommand, RevisionService};
use crate::search_pack::PackHitParams;
use crate::telemetry;
use crate::util::{check_path_allowlist, non_blank};

/// Revisions returned per page when `limit` is absent.
const DEFAULT_REVISIONS_LIMIT: usize = 50;
/// Largest revisions page a client may request.
const MAX_REVISIONS_LIMIT: usize = 200;

pub(super) fn routes() -> Router<HttpState> {
    Router::new()
        .route("/v1/search", post(search_http))
        .route("/v1/pack-context", post(pack_context_http))
        .route("/v1/multi-get", post(multi_get))
        .route("/v1/expand-chunks", get(expand_chunks))
        .route("/v1/find-similar", get(find_similar))
        .route("/v1/documents", get(documents))
        .route("/v1/source-file", get(source_file))
        .route("/v1/revisions", get(revisions))
        .route("/v1/revisions/snapshot", get(revision_snapshot))
        .route("/v1/revisions/diff", get(revision_diff))
        .route("/v1/revisions/restore", post(restore_revision))
}

const MAX_SOURCE_FILE_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Deserialize)]
struct SourceFileQuery {
    document_id: String,
}

async fn source_file(
    State(state): State<HttpState>,
    Query(query): Query<SourceFileQuery>,
) -> axum::response::Response {
    let store = state.store.clone();
    let ingest_roots = state.config.ingest_roots.clone();
    let document_id = query.document_id;
    let path = match super::run_blocking("source document", move || {
        let Some(document) = store.documents().get_document(&document_id)? else {
            return Err(AppError::not_found("document not found"));
        };
        let Some(source_file) = document.source_file.as_deref() else {
            return Err(AppError::not_found("document has no original source file"));
        };
        // Resolve symlinks once off the async worker and check the very path
        // that will be read against allowlist, live-DB, exclusion, and provenance.
        let requested = std::path::Path::new(source_file);
        let canonical = requested.canonicalize().ok();
        let path = canonical.as_deref().unwrap_or(requested);
        check_path_allowlist(path, &ingest_roots)
            .map_err(|error| AppError::forbidden(error.to_string()))?;
        crate::util::path::refuse_live_database_target(path, store.path())?;
        let excluded = ingest_roots.iter().any(|root| {
            let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            crate::source_scan::is_explicitly_excluded_source_path(&root_canon, path)
        });
        if excluded {
            return Err(AppError::forbidden(
                "source path is inside an excluded directory",
            ));
        }
        let file_uri_canon = format!("file://{}", path.display());
        let file_uri_raw = format!("file://{source_file}");
        let uri_matches = document.uri == file_uri_canon || document.uri == file_uri_raw;
        let provenance_ok = if uri_matches {
            true
        } else {
            let path_str = path.to_string_lossy().into_owned();
            store
                .source_manifest()
                .has_source_manifest_for_document(&path_str, &document.id)?
                || (source_file != path_str
                    && store
                        .source_manifest()
                        .has_source_manifest_for_document(source_file, &document.id)?)
        };
        if !provenance_ok {
            return Err(AppError::forbidden(
                "source file is not backed by an ingested disk source",
            ));
        }
        Ok(path.to_path_buf())
    })
    .await
    {
        Ok(path) => path,
        Err(error) => return api_err(error),
    };
    let mut file = match tokio::fs::File::open(&path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return api_err(AppError::not_found("original source file no longer exists"));
        }
        Err(error) => return api_err(error.into()),
    };
    let metadata = match file.metadata().await {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return api_err(AppError::not_found("source path is not a regular file")),
        Err(error) => return api_err(error.into()),
    };
    if metadata.len() > MAX_SOURCE_FILE_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({"ok": false, "code": "SOURCE_FILE_TOO_LARGE", "max_bytes": MAX_SOURCE_FILE_BYTES})),
        )
            .into_response();
    }
    let mut bytes = Vec::with_capacity((metadata.len() as usize).min(1024 * 1024));
    if let Err(error) = tokio::io::AsyncReadExt::read_to_end(
        &mut tokio::io::AsyncReadExt::take(&mut file, MAX_SOURCE_FILE_BYTES + 1),
        &mut bytes,
    )
    .await
    {
        return api_err(error.into());
    }
    if bytes.len() as u64 > MAX_SOURCE_FILE_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({"ok": false, "code": "SOURCE_FILE_TOO_LARGE", "max_bytes": MAX_SOURCE_FILE_BYTES})),
        )
            .into_response();
    }
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("source-file");
    let mut response = Body::from(bytes).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(source_content_type(&path)),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        content_disposition_attachment(filename),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    crate::activity::record_rag_action(source_download_audit_action());
    response
}

fn content_disposition_attachment(filename: &str) -> HeaderValue {
    let ascii_raw: String = filename
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let ascii_name = if ascii_raw.trim_matches('_').is_empty() {
        "source-file"
    } else {
        ascii_raw.as_str()
    };
    let mut encoded = String::with_capacity(filename.len());
    for byte in filename.as_bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
            encoded.push(*byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut encoded, "%{byte:02X}");
        }
    }
    HeaderValue::from_str(&format!(
        "attachment; filename=\"{ascii_name}\"; filename*=UTF-8''{encoded}"
    ))
    .unwrap_or_else(|_| HeaderValue::from_static("attachment; filename=\"source-file\""))
}

fn source_download_audit_action() -> &'static str {
    // The activity feed is shared across clients, so resource identifiers stay private.
    "download_source_file"
}

fn source_content_type(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("pdf") => "application/pdf",
        Some("json") => "application/json",
        Some("html" | "htm") => "text/plain; charset=utf-8",
        Some("md" | "txt" | "rs" | "py" | "js" | "ts" | "css" | "csv") => {
            "text/plain; charset=utf-8"
        }
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

#[derive(Deserialize)]
struct RevisionsQuery {
    document_id: String,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    cursor: Option<String>,
}

async fn revisions(
    State(state): State<HttpState>,
    Query(query): Query<RevisionsQuery>,
) -> impl IntoResponse {
    let limit = query
        .limit
        .unwrap_or(DEFAULT_REVISIONS_LIMIT)
        .clamp(1, MAX_REVISIONS_LIMIT);
    let offset = match decode_cursor(query.cursor.as_deref()) {
        Ok(value) => value,
        Err(error) => return api_err(error),
    };
    let store = state.store.clone();
    let document_id = query.document_id;
    let page = super::run_blocking("revision catalog", move || {
        store
            .documents()
            .list_document_revision_summaries(&document_id, limit, offset)
    })
    .await;
    match page {
        Ok(page) => {
            let next_cursor = (offset + page.items.len() < page.total as usize)
                .then(|| encode_cursor(offset + page.items.len()));
            api_ok(json!({
                "ok":true,
                "items":page.items,
                "page":{"limit":limit,"next_cursor":next_cursor,"total":page.total}
            }))
        }
        Err(error) => api_err(error),
    }
}

#[derive(Deserialize)]
struct RevisionSnapshotQuery {
    document_id: String,
    revision: i64,
}

async fn revision_snapshot(
    State(state): State<HttpState>,
    Query(query): Query<RevisionSnapshotQuery>,
) -> impl IntoResponse {
    let store = state.store.clone();
    let embedder = state.embedder.clone();
    let config = state.config.clone();
    let result = super::run_blocking("revision snapshot", move || {
        RevisionService::new(&store, &embedder, &config)
            .snapshot_at(&query.document_id, query.revision)
    })
    .await;
    match result {
        Ok(snapshot) => api_ok(json!({"ok":true, "result":snapshot})),
        Err(error) => api_err(error),
    }
}

async fn restore_revision(
    State(state): State<HttpState>,
    Json(command): Json<RestoreRevisionCommand>,
) -> impl IntoResponse {
    match RevisionService::new(&state.store, &state.embedder, &state.config)
        .restore(command)
        .await
    {
        Ok(result) => api_ok(json!({"ok": true, "result": result})),
        Err(error) => api_err(error),
    }
}

#[derive(Deserialize)]
struct RevisionDiffQuery {
    document_id: String,
    from_revision: i64,
    #[serde(default)]
    to_revision: Option<i64>,
}

async fn revision_diff(
    State(state): State<HttpState>,
    Query(query): Query<RevisionDiffQuery>,
) -> impl IntoResponse {
    let store = state.store.clone();
    let embedder = state.embedder.clone();
    let config = state.config.clone();
    let result = super::run_blocking("revision diff", move || {
        RevisionService::new(&store, &embedder, &config).diff(
            &query.document_id,
            query.from_revision,
            query.to_revision,
        )
    })
    .await;
    match result {
        Ok(result) => api_ok(json!({"ok": true, "result": result})),
        Err(error) => api_err(error),
    }
}

/// Full `SearchParams` mirror (same names as the MCP `search` tool).
#[derive(Clone, serde::Serialize, Deserialize)]
pub(super) struct SearchBody {
    pub(super) query: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    top_k: Option<usize>,
    #[serde(default)]
    document_id: Option<String>,
    #[serde(default)]
    wing: Option<String>,
    #[serde(default)]
    room: Option<String>,
    #[serde(default)]
    layer: Option<String>,
    #[serde(default)]
    source_file: Option<String>,
    #[serde(default)]
    include_archived: bool,
    #[serde(default)]
    min_score: Option<f32>,
    /// `mmr` | `collapse_by_document`.
    #[serde(default)]
    diversity: Option<String>,
    /// `document` | `none`.
    #[serde(default)]
    group_by: Option<String>,
    #[serde(default)]
    recency_half_life_days: Option<f64>,
    #[serde(default)]
    max_context_tokens: Option<usize>,
    #[serde(default)]
    max_chunks_per_document: Option<usize>,
    /// `neighbors` | `parent_section` | `parent`.
    #[serde(default)]
    context_expansion: Option<String>,
    #[serde(default)]
    neighbor_chunks: Option<usize>,
    #[serde(default)]
    rrf_k: Option<f32>,
    /// When true and `RAG_RERANK_PROVIDER` is configured, rerank candidates
    /// before returning `top_k` hits (fallback keeps un-reranked ranking).
    #[serde(default)]
    rerank: Option<bool>,
    /// When true, the server rewrites the query via the chat LLM and fuses
    /// per-variant searches with RRF (`RAG_QUERY_REWRITE_*`). Default false.
    #[serde(default)]
    rewrite: Option<bool>,
    /// When true, the server embeds an LLM hypothetical answer passage as an
    /// extra dense leg (`RAG_HYDE_*`; vec/hybrid only). Default false.
    #[serde(default)]
    hyde: Option<bool>,
    #[serde(default)]
    timeout_ms: Option<u64>,
    /// When true, response includes a local retrieval `trace` with spans and source versions.
    #[serde(default)]
    include_trace: bool,
    /// When true with `include_trace`, also persist the trace into `eval_traces`.
    #[serde(default)]
    persist_trace: bool,
}

impl SearchBody {
    /// The transport-neutral search request for this body.
    pub(super) fn to_request(&self) -> retrieval::SearchRequest {
        retrieval::SearchRequest {
            query: self.query.clone(),
            mode: self.mode.clone(),
            top_k: self.top_k,
            document_id: self.document_id.clone(),
            wing: self.wing.clone(),
            room: self.room.clone(),
            layer: self.layer.clone(),
            source_file: self.source_file.clone(),
            include_archived: self.include_archived,
            min_score: self.min_score,
            diversity: self.diversity.clone(),
            group_by: self.group_by.clone(),
            recency_half_life_days: self.recency_half_life_days,
            max_context_tokens: self.max_context_tokens,
            max_chunks_per_document: self.max_chunks_per_document,
            context_expansion: self.context_expansion.clone(),
            neighbor_chunks: self.neighbor_chunks,
            timeout_ms: self.timeout_ms,
            rrf_k: self.rrf_k,
            rerank: self.rerank,
            rewrite: self.rewrite,
            hyde: self.hyde,
        }
    }
}

/// Resolved mode and ranked hits for an in-process caller (eval, feedback):
/// the search use case directly, no handler → bytes → JSON round trip.
pub(super) async fn run_search(
    state: &HttpState,
    body: &SearchBody,
) -> Result<(String, Vec<SearchHit>), AppError> {
    let command = body.to_request().into_command(&state.config);
    let mode = retrieval::resolve_search_mode(command.mode.as_deref(), command.default_mode)?;
    let hits = state.search_use_case().search_command(command).await?;
    Ok((mode.as_str().to_string(), hits))
}

pub(super) async fn search_http(
    State(state): State<HttpState>,
    Json(body): Json<SearchBody>,
) -> impl IntoResponse {
    let audit_args = search_audit_args(&body);
    let include_trace = body.include_trace;
    let persist_trace = body.persist_trace;
    let call = telemetry::begin("http", "http", "search", Some(&audit_args));
    let command = body.to_request().into_command(&state.config);
    let resolved_mode =
        match retrieval::resolve_search_mode(command.mode.as_deref(), command.default_mode) {
            Ok(mode) => mode,
            Err(error) => {
                call.finish(false, Some(error.code().into()), None);
                return api_err(error);
            }
        };
    let mode = resolved_mode.as_str();
    let search_span = include_trace.then(|| SpanBuilder::start("search").attr("mode", mode));
    let search = state.search_use_case();
    match search.search_command(command).await {
        Ok(hits) => {
            call.finish(true, None, Some(format!("{} hits", hits.len())));
            let timings = hits.first().and_then(|hit| hit.explanation.clone());
            let mut response = json!({
                "ok": true,
                "mode": mode,
                "count": hits.len(),
                "timings": timings,
                "items": hits,
            });
            if let Some(builder) = search_span {
                let versions = search.source_versions(&hits);
                let span = builder
                    .attr("hit_count", hits.len() as u64)
                    .attr("source_versions", source_versions_json(&versions))
                    .finish();
                let mut trace = RetrievalTrace::new("search");
                trace.push(span);
                if persist_trace {
                    search.persist_trace(&trace);
                }
                if let Some(obj) = response.as_object_mut() {
                    obj.insert("trace".into(), json!(trace));
                }
            }
            api_ok(response)
        }
        Err(error) => {
            call.finish(false, Some(error.code().into()), None);
            api_err(error)
        }
    }
}

fn search_audit_args(body: &SearchBody) -> serde_json::Value {
    // Calls are visible to every client in the operations feed. Keep useful
    // shape diagnostics but never persist query text or resource identifiers.
    json!({"mode": body.mode, "top_k": body.top_k})
}

/// `pack_context` mirror: full citation-block budget, including headers and expansion.
#[derive(Deserialize)]
struct PackContextBody {
    hits: Vec<PackHitParams>,
    #[serde(default)]
    /// Estimated prompt-block tokens; 0 returns an empty pack.
    max_tokens: Option<usize>,
    #[serde(default)]
    context_expansion: Option<String>,
    #[serde(default)]
    neighbor_chunks: Option<usize>,
    #[serde(default)]
    include_trace: bool,
    #[serde(default)]
    persist_trace: bool,
    /// Optional prior search trace to extend (search → pack path).
    #[serde(default)]
    prior_trace: Option<RetrievalTrace>,
}

async fn pack_context_http(
    State(state): State<HttpState>,
    Json(body): Json<PackContextBody>,
) -> impl IntoResponse {
    let request = PackContextRequest {
        hits: body.hits.into_iter().map(SearchHit::from).collect(),
        max_tokens: body.max_tokens,
        context_expansion: body.context_expansion,
        neighbor_chunks: body.neighbor_chunks,
        trace: TraceOptions {
            include: body.include_trace,
            persist: body.persist_trace,
            prior: body.prior_trace,
        },
    };
    match state.search_use_case().pack_context(request).await {
        Ok(packed) => api_ok(with_ok(packed)),
        Err(error) => api_err(error),
    }
}

/// HTTP success envelope: the use-case result with `ok: true` added.
pub(super) fn with_ok(value: impl serde::Serialize) -> serde_json::Value {
    let mut value = serde_json::to_value(value).unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert("ok".into(), json!(true));
    }
    value
}

#[derive(Deserialize)]
struct MultiGetBody {
    document_ids: Vec<String>,
    #[serde(default)]
    include_chunks: bool,
    #[serde(default)]
    chunk_limit: Option<usize>,
}

async fn multi_get(
    State(state): State<HttpState>,
    Json(body): Json<MultiGetBody>,
) -> impl IntoResponse {
    let command = MultiGetCommand {
        document_ids: body.document_ids,
        include_chunks: body.include_chunks,
        chunk_limit: body.chunk_limit,
    };
    match state.search_use_case().multi_get(command).await {
        Ok(result) => api_ok(with_ok(result)),
        Err(error) => api_err(error),
    }
}

#[derive(Deserialize)]
struct ExpandQuery {
    document_id: String,
    chunk_index: i32,
    #[serde(default)]
    radius: Option<u32>,
}

async fn expand_chunks(
    State(state): State<HttpState>,
    Query(query): Query<ExpandQuery>,
) -> impl IntoResponse {
    let store = state.store.clone();
    let result = super::run_blocking("expand chunks", move || {
        retrieval::expand_chunks(
            &store,
            &query.document_id,
            query.chunk_index,
            query.radius.unwrap_or(1),
        )
    })
    .await;
    match result {
        Ok(items) => api_ok(json!({"ok": true, "items": items})),
        Err(error) => api_err(error),
    }
}

#[derive(Deserialize)]
struct SimilarQuery {
    document_id: String,
    #[serde(default)]
    top_k: Option<usize>,
    #[serde(default)]
    wing: Option<String>,
    #[serde(default)]
    room: Option<String>,
}

impl SimilarQuery {
    /// Same scope as MCP `find_similar`; blank values are dropped by the service.
    fn into_command(self, config: &crate::config::Config) -> SimilarDocumentsQuery {
        SimilarDocumentsQuery {
            document_id: self.document_id,
            top_k: self.top_k.unwrap_or(config.default_top_k),
            wing: self.wing,
            room: self.room,
            fts_stemmer: config.fts_stemmer.clone(),
        }
    }
}

async fn find_similar(
    State(state): State<HttpState>,
    Query(query): Query<SimilarQuery>,
) -> impl IntoResponse {
    let query = query.into_command(&state.config);
    let store = state.store.clone();
    let config = state.config.clone();
    let result = super::run_blocking("find similar", move || {
        retrieval::find_similar(&store, &config, query)
    })
    .await;
    match result {
        Ok(items) => api_ok(json!({"ok": true, "items": items})),
        Err(error) => api_err(error),
    }
}

#[derive(Deserialize)]
struct DocumentsQuery {
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    wing: Option<String>,
    #[serde(default)]
    room: Option<String>,
    #[serde(default)]
    layer: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    /// `true` keeps only documents a resolved wiki page links to, `false` only the
    /// compile debt.
    #[serde(default)]
    compiled: Option<bool>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    include_archived: bool,
}

async fn documents(
    State(state): State<HttpState>,
    Query(query): Query<DocumentsQuery>,
) -> impl IntoResponse {
    let limit = query
        .limit
        .unwrap_or(DEFAULT_CATALOG_PAGE_SIZE)
        .clamp(1, MAX_CATALOG_PAGE_SIZE);
    let offset = match decode_cursor(query.cursor.as_deref()) {
        Ok(value) => value,
        Err(error) => return api_err(error),
    };
    let filter = DocumentCatalogFilter {
        q: non_blank(query.q),
        wing: non_blank(query.wing),
        room: non_blank(query.room),
        source_file: None,
        layer: non_blank(query.layer),
        kind: non_blank(query.kind),
        compiled: query.compiled,
        status: non_blank(query.status),
        include_archived: query.include_archived,
        limit,
        offset,
    };
    let store = state.store.clone();
    let page = super::run_blocking("document catalog", move || {
        store.documents().list_document_catalog(&filter)
    })
    .await;
    match page {
        Ok(page) => {
            let next_cursor = (offset + page.items.len() < page.total as usize)
                .then(|| encode_cursor(offset + page.items.len()));
            api_ok(json!({
                "ok": true,
                "items": page.items,
                "page": {"limit": limit, "next_cursor": next_cursor, "total": page.total},
            }))
        }
        Err(error) => api_err(error),
    }
}

pub(super) fn encode_cursor(offset: usize) -> String {
    format!("v1:{offset}")
}

pub(super) fn decode_cursor(cursor: Option<&str>) -> Result<usize, AppError> {
    match cursor {
        None | Some("") => Ok(0),
        Some(value) => value
            .strip_prefix("v1:")
            .and_then(|offset| offset.parse().ok())
            .ok_or_else(|| AppError::invalid("invalid cursor")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pack_context_http_enforces_complete_context_budget() {
        let root = tempfile::tempdir().unwrap();
        let config = crate::config::Config {
            db_path: root.path().join("pack-http.duckdb"),
            embedding_dims: 2,
            ..crate::config::Config::for_tests()
        };
        let store = std::sync::Arc::new(crate::testkit::open_test_store(&config.db_path).unwrap());
        let state = HttpState::from_context(
            crate::context::AppContext::with_store(
                store,
                std::sync::Arc::new(crate::embeddings::MockEmbedder::new(2)),
                config,
            ),
            false,
        );
        for budget in [0, 1, 32] {
            let input: PackContextBody = serde_json::from_value(json!({
                "max_tokens": budget,
                "hits": [{"chunk_id":"c", "document_id":"d", "document_title":"Doc", "document_uri":"doc://d", "chunk_index":0, "score":0.9, "content":"expanded body ".repeat(2_000), "snippet":"hidden source ".repeat(2_000)}],
            })).unwrap();
            let response = pack_context_http(State(state.clone()), Json(input))
                .await
                .into_response();
            assert_eq!(response.status(), axum::http::StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 1_000_000)
                .await
                .unwrap();
            let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert!(result["total_tokens"].as_u64().unwrap() <= budget);
            assert_eq!(
                crate::search_pack::estimate_tokens(result["context_text"].as_str().unwrap()),
                result["total_tokens"].as_u64().unwrap() as usize
            );
            assert!(
                !String::from_utf8(bytes.to_vec())
                    .unwrap()
                    .contains("hidden source")
            );
            if budget < 32 {
                assert!(result["hits"].as_array().unwrap().is_empty());
            } else {
                assert_eq!(result["hits"].as_array().unwrap().len(), 1);
            }
        }
    }

    #[test]
    fn find_similar_http_keeps_the_project_scope() {
        let query: SimilarQuery =
            serde_json::from_value(json!({"document_id": "d", "wing": "rag", "room": "src"}))
                .unwrap();
        let command = query.into_command(&crate::config::Config::for_tests());
        assert_eq!(command.wing.as_deref(), Some("rag"));
        assert_eq!(command.room.as_deref(), Some("src"));
    }

    #[test]
    fn source_download_activity_does_not_expose_resource_identifiers() {
        let action = source_download_audit_action();
        assert_eq!(action, "download_source_file");
        assert!(!action.contains("document_id"));
        assert!(!action.contains("secret-file.md"));
    }

    #[test]
    fn search_activity_does_not_expose_query_text() {
        let body = SearchBody {
            query: "private acquisition plan".into(),
            mode: Some("hybrid".into()),
            top_k: Some(7),
            document_id: Some("secret-document".into()),
            wing: Some("confidential-project".into()),
            room: None,
            layer: None,
            source_file: Some("/private/strategy.md".into()),
            include_archived: false,
            min_score: None,
            diversity: None,
            group_by: None,
            recency_half_life_days: None,
            max_context_tokens: None,
            max_chunks_per_document: None,
            context_expansion: None,
            neighbor_chunks: None,
            rrf_k: Some(30.0),
            rerank: None,
            rewrite: None,
            hyde: None,
            timeout_ms: Some(1_000),
            include_trace: false,
            persist_trace: false,
        };
        let serialized = search_audit_args(&body).to_string();
        assert_eq!(serialized, r#"{"mode":"hybrid","top_k":7}"#);
        for secret in [
            "private acquisition plan",
            "secret-document",
            "confidential-project",
            "/private/strategy.md",
        ] {
            assert!(!serialized.contains(secret));
        }

        let error = AppError::invalid("private acquisition plan");
        assert_eq!(error.code(), "INVALID_REQUEST");
        assert!(!error.code().contains("private"));
    }

    #[tokio::test]
    async fn source_file_non_ascii_html_keeps_disposition_and_sandbox_headers() {
        let root = tempfile::tempdir().unwrap();
        let html_path = root.path().join("отчёт.html");
        std::fs::write(&html_path, "<script>alert(1)</script>").unwrap();
        let canon = html_path.canonicalize().unwrap();
        let config = crate::config::Config {
            db_path: root.path().join("source-file-xss.lin"),
            embedding_dims: 2,
            ingest_roots: vec![root.path().to_path_buf()],
            ..crate::config::Config::for_tests()
        };
        let store = std::sync::Arc::new(crate::testkit::open_test_store(&config.db_path).unwrap());
        let doc = crate::models::Document {
            id: "doc-html".into(),
            uri: format!("file://{}", canon.display()),
            title: "отчёт.html".into(),
            content: "alert(1)".into(),
            source_file: Some(canon.display().to_string()),
            ..crate::models::Document::default()
        };
        store.documents().upsert_document(&doc).unwrap();
        let state = HttpState::from_context(
            crate::context::AppContext::with_store(
                store,
                std::sync::Arc::new(crate::embeddings::MockEmbedder::new(2)),
                config,
            ),
            false,
        );
        let response = source_file(
            State(state),
            Query(SourceFileQuery {
                document_id: "doc-html".into(),
            }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let headers = response.headers();
        assert_eq!(
            headers.get(header::CONTENT_TYPE).unwrap().to_str().unwrap(),
            "text/plain; charset=utf-8"
        );
        let disp = headers
            .get(header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(disp.starts_with("attachment; filename="), "{disp}");
        assert!(disp.contains("filename*=UTF-8''"), "{disp}");
        assert_eq!(
            headers
                .get(header::CONTENT_SECURITY_POLICY)
                .unwrap()
                .to_str()
                .unwrap(),
            "sandbox; default-src 'none'"
        );
        assert_eq!(
            headers
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .unwrap()
                .to_str()
                .unwrap(),
            "nosniff"
        );
        assert_eq!(
            headers
                .get(header::X_FRAME_OPTIONS)
                .unwrap()
                .to_str()
                .unwrap(),
            "DENY"
        );
    }

    #[tokio::test]
    async fn source_file_rejects_arbitrary_path_without_disk_provenance() {
        let root = tempfile::tempdir().unwrap();
        let secret_path = root.path().join("secret.bin");
        std::fs::write(&secret_path, [0u8, 1, 2, 3]).unwrap();
        let config = crate::config::Config {
            db_path: root.path().join("source-file-prov.lin"),
            embedding_dims: 2,
            ingest_roots: vec![root.path().to_path_buf()],
            ..crate::config::Config::for_tests()
        };
        let store = std::sync::Arc::new(crate::testkit::open_test_store(&config.db_path).unwrap());
        let doc = crate::models::Document {
            id: "doc-raw-smuggle".into(),
            uri: "palace://rag/src/smuggle".into(),
            title: "Smuggled".into(),
            content: "hello".into(),
            source_file: Some(secret_path.display().to_string()),
            ..crate::models::Document::default()
        };
        store.documents().upsert_document(&doc).unwrap();
        let state = HttpState::from_context(
            crate::context::AppContext::with_store(
                store,
                std::sync::Arc::new(crate::embeddings::MockEmbedder::new(2)),
                config,
            ),
            false,
        );
        let response = source_file(
            State(state),
            Query(SourceFileQuery {
                document_id: "doc-raw-smuggle".into(),
            }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::FORBIDDEN);
    }
}
