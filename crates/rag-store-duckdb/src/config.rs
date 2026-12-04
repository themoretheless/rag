//! Environment-backed configuration for the RAG MCP server.

use std::env;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::str::FromStr;

use crate::error::AppError;
use crate::models::SearchMode;

mod http_hosts;
pub mod limits;
pub mod providers;
pub use http_hosts::configured_http_allowed_hosts;

/// `RAG_AUTO_SYNC_INTERVAL_SECS` default (hourly).
const DEFAULT_AUTO_SYNC_INTERVAL_SECS: u64 = 3600;
/// `RAG_STARTUP_WARN_MS` default: start-up phases at least this slow log a warning.
const DEFAULT_STARTUP_WARN_MS: u64 = 30_000;
/// `RAG_AUTO_BACKUP_INTERVAL_SECS` default (daily).
const DEFAULT_AUTO_BACKUP_INTERVAL_SECS: u64 = 86_400;

/// Embedding backend selected via `RAG_EMBEDDING_PROVIDER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingProviderKind {
    Mock,
    /// OpenAI or any OpenAI-compatible `/v1/embeddings` server (cloud, Ollama, LM Studio).
    OpenAi,
    /// Native Ollama embeddings (`POST /api/embeddings` or batch `/api/embed`).
    /// Base URL may be `http://127.0.0.1:11434` or `.../v1` (the `/v1` suffix is stripped for native calls;
    /// when the URL ends with `/v1`, the OpenAI-compatible path is used instead via an `OpenAi`-style client).
    Ollama,
}

impl FromStr for EmbeddingProviderKind {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mock" => Ok(Self::Mock),
            "openai" | "openai_compat" => Ok(Self::OpenAi),
            "ollama" => Ok(Self::Ollama),
            other => Err(AppError::config(format!(
                "invalid RAG_EMBEDDING_PROVIDER '{other}': expected 'mock', 'openai', \
                 'openai_compat', or 'ollama'"
            ))),
        }
    }
}

impl EmbeddingProviderKind {
    /// Wire / manifest name for this provider.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mock => "mock",
            Self::OpenAi => "openai",
            Self::Ollama => "ollama",
        }
    }
}

/// Source-code splitting policy selected via `RAG_CODE_CHUNKING`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CodeChunkingMode {
    /// Split rust/python/js/ts by top-level items (functions, classes, impl
    /// blocks) with `symbol` / `symbol_kind` chunk metadata; oversized items
    /// window-split inside their own span. Other languages fall back to
    /// window splitting.
    #[default]
    Structural,
    /// Legacy boundary-preferring char windows for every source file.
    Window,
}

impl FromStr for CodeChunkingMode {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "structural" | "items" => Ok(Self::Structural),
            "window" | "legacy" => Ok(Self::Window),
            other => Err(AppError::config(format!(
                "invalid RAG_CODE_CHUNKING '{other}': expected 'structural' or 'window'"
            ))),
        }
    }
}

/// Runtime configuration loaded from environment variables.
#[derive(Debug, Clone)]
pub struct Config {
    pub db_path: PathBuf,
    pub embedding_provider: EmbeddingProviderKind,
    pub embedding_base_url: String,
    pub embedding_api_key: Secret,
    pub embedding_model: String,
    pub embedding_dims: usize,
    pub chunk_size: usize,
    pub chunk_overlap: usize,
    /// Source-code splitting policy (`RAG_CODE_CHUNKING`: `structural` default
    /// | `window`). `window` restores the pre-v17 boundary-preferring splitter.
    pub code_chunking: CodeChunkingMode,
    pub default_top_k: usize,
    /// Path allowlist for `ingest_file` (and later directory/watch). Empty = no roots allowed.
    pub ingest_roots: Vec<PathBuf>,
    /// Default token budget when packing search hits into a context window.
    pub max_context_tokens: usize,
    /// Max chunks retained per document when applying diversity collapse.
    pub max_chunks_per_doc: usize,
    /// FTS stemmer name (`porter`, language names, or `none` for CJK/code).
    pub fts_stemmer: String,
    /// Default `search` mode when the tool omits `mode`.
    pub default_search_mode: SearchMode,
    /// Chat provider preset (`RAG_LLM_PROVIDER`: ollama|openai|codex|claude|kimi|deepseek|custom).
    pub llm_provider: providers::LlmProviderKind,
    /// API base URL (provider default unless `RAG_LLM_BASE_URL` set).
    pub llm_base_url: String,
    /// Chat model name (provider default unless `RAG_LLM_MODEL` set).
    pub llm_model: String,
    /// API key (`RAG_LLM_API_KEY` or provider-specific env; see docs/LLM_PROVIDERS.md).
    pub llm_api_key: Secret,
    /// When false, compile_source / chat tools refuse with a clear error.
    pub llm_enabled: bool,
    /// HTTP timeout for chat/completions (`RAG_LLM_TIMEOUT_SECS`, default **120**).
    pub llm_timeout_secs: u64,
    /// Max completion tokens per chat request (`RAG_LLM_MAX_TOKENS`, default **4096**).
    pub llm_max_tokens: usize,
    /// Max documents touched per maintenance run (`RAG_MAINT_MAX_DOCS`, default **50**).
    pub maint_max_docs: usize,
    /// Cosine similarity θ for near-duplicate detection
    /// (`RAG_MAINT_NEAR_DUP_THRESHOLD`, default **0.92**). Values in (0, 1].
    pub maint_near_dup_threshold: f64,
    /// Public MCP tool surface (`RAG_TOOLS`: `spine` default | `full`).
    pub tool_surface: ToolSurface,
    /// Optional HTTP gateway (`RAG_HTTP_BIND`, e.g. `127.0.0.1:7432`).
    /// Empty = disabled. Same process / DuckDB: graph UI routes + streamable MCP at `/mcp`.
    pub http_bind: Option<String>,
    /// When true, wiki page **updates** require `if_match_revision` / etag (CAS).
    /// Env: `RAG_WIKI_REQUIRE_IF_MATCH` (default **false**). Creates may still omit it.
    /// Omit-if-match = last-write-wins when this flag is false.
    pub wiki_require_if_match: bool,
    /// Superseded revisions kept per document; older ones are deleted when a new
    /// one is recorded. `0` (default) keeps every revision.
    /// Env: `RAG_DOCUMENT_REVISION_RETENTION`.
    pub document_revision_retention: usize,
    /// Rerank backend (`RAG_RERANK_PROVIDER`: off|mock|openai_compat|ollama, default **off**).
    pub rerank_provider: providers::RerankProviderKind,
    /// Rerank API base URL (`RAG_RERANK_BASE_URL`).
    pub rerank_base_url: String,
    /// Rerank API key (`RAG_RERANK_API_KEY`; optional for local endpoints).
    pub rerank_api_key: String,
    /// Rerank model name (`RAG_RERANK_MODEL`).
    pub rerank_model: String,
    /// Candidate pool reranked when `rerank=true` (`RAG_RERANK_TOP_N`, default **50**).
    pub rerank_top_n: usize,
    /// HTTP timeout for rerank requests (`RAG_RERANK_TIMEOUT_SECS`, default **30**).
    pub rerank_timeout_secs: u64,
    /// Rewrite variants requested when `rewrite=true` (`RAG_QUERY_REWRITE_VARIANTS`, default **3**, cap 8).
    pub query_rewrite_variants: usize,
    /// Optional chat provider override for query rewriting (`RAG_QUERY_REWRITE_PROVIDER`; default reuses `RAG_LLM_PROVIDER`).
    pub query_rewrite_provider: Option<providers::LlmProviderKind>,
    /// Optional model override for query rewriting (`RAG_QUERY_REWRITE_MODEL`; default reuses `RAG_LLM_MODEL`).
    pub query_rewrite_model: Option<String>,
    /// Bounded in-process rewrite cache size (`RAG_QUERY_REWRITE_CACHE_SIZE`, default **256**, 0 disables).
    pub query_rewrite_cache_size: usize,
    /// Optional chat provider override for HyDE (`RAG_HYDE_PROVIDER`; default reuses `RAG_LLM_PROVIDER`).
    pub hyde_provider: Option<providers::LlmProviderKind>,
    /// Optional model override for HyDE (`RAG_HYDE_MODEL`; default reuses `RAG_LLM_MODEL`).
    pub hyde_model: Option<String>,
    /// Bounded in-process HyDE cache size (`RAG_HYDE_CACHE_SIZE`, default **256**, 0 disables).
    pub hyde_cache_size: usize,
    /// Host allowlist for `ingest_url` (`RAG_INGEST_URL_ALLOW`, comma-separated
    /// host patterns; `*.example.com` matches subdomains). Empty = `ingest_url`
    /// is disabled and refuses every URL with a clear error.
    pub ingest_url_allow: Vec<String>,
    /// Let `ingest_url` reach loopback, link-local and private addresses
    /// (`RAG_INGEST_URL_ALLOW_PRIVATE`, default **false**).
    pub ingest_url_allow_private: bool,
    /// HTTP timeout for `ingest_url` fetches (`RAG_INGEST_URL_TIMEOUT_SECS`, default **30**).
    pub ingest_url_timeout_secs: u64,
    /// Max response bytes accepted by `ingest_url` (`RAG_INGEST_URL_MAX_BYTES`,
    /// default **10 MiB**). Responses without a bounded body are refused.
    pub ingest_url_max_bytes: usize,
    /// Max documents re-embedded per migration batch (`RAG_REEMBED_BATCH`,
    /// default **100**). Migration batches are resumable; repeat until
    /// `reembed_status` reports zero pending documents.
    pub reembed_batch: usize,
    /// FTS dirty-generation gap that triggers an automatic reindex in the
    /// maintenance loop (`RAG_FTS_STALE_GENERATION_THRESHOLD`, default **64**;
    /// **0** disables auto-reindex). Surfaced in `/v1/status`.
    pub fts_stale_generation_threshold: u64,
    /// Maintenance-loop interval for FTS staleness checks
    /// (`RAG_FTS_MAINT_INTERVAL_SECS`, default **300**).
    pub fts_maint_interval_secs: u64,
    /// Extra allowed `Host` values for the HTTP gateway and MCP-over-HTTP.
    /// Env: `RAG_HTTP_ALLOWED_HOSTS` (comma-separated), unset = loopback only.
    pub http_allowed_hosts: Option<String>,
    /// Browser origins, besides the gateway's own, whose requests the HTTP
    /// gateway accepts. Env: `RAG_HTTP_ALLOWED_ORIGINS` (comma-separated);
    /// unset = the dev web UI origins, and only when a token is required.
    pub http_allowed_origins: Option<String>,
    /// Directories synced periodically by the MCP server.
    /// Env: `RAG_AUTO_SYNC_ROOTS` (`;`-separated); empty disables auto-sync.
    pub auto_sync_roots: Vec<String>,
    /// Seconds between auto-sync cycles. Env: `RAG_AUTO_SYNC_INTERVAL_SECS` (default 3600).
    pub auto_sync_interval_secs: u64,
    /// Eval history JSONL served by `GET /v1/eval/history`. Env: `RAG_EVAL_HISTORY`.
    /// Never taken from a request, so the gateway cannot read arbitrary files.
    pub eval_history_path: Option<PathBuf>,
    /// Display name of this sync node. Env: `RAG_NODE_NAME` (default: node id).
    pub sync_node_name: Option<String>,
    /// Replica pull interval in seconds. Env: `RAG_SYNC_INTERVAL_SECS` (default 5, min 1).
    pub sync_interval_secs: u64,
    /// Storage adapter name. Env: `RAG_STORAGE_BACKEND` (default `duckdb`).
    pub storage_backend: String,
    /// Markdown vault root for `storage_backend = markdown`. Env: `RAG_VAULT_PATH`.
    pub vault_path: Option<PathBuf>,
    /// PID metadata file. Env: `RAG_PID_FILE` (default: `<db_path>.pid`).
    pub pid_file: Option<PathBuf>,
    /// WAL size reported as too large by health/doctor. Env: `RAG_WAL_WARN_BYTES`.
    pub wal_warn_bytes: u64,
    /// Start-up phase duration that logs a warning. Env: `RAG_STARTUP_WARN_MS`.
    pub startup_warn_ms: u64,
    /// Automatic snapshot directory; `None` disables the loop. Env: `RAG_AUTO_BACKUP_DIR`.
    pub auto_backup_dir: Option<PathBuf>,
    /// Env: `RAG_AUTO_BACKUP_INTERVAL_SECS` (default one day, min 1).
    pub auto_backup_interval_secs: u64,
    /// Snapshots kept by retention. Env: `RAG_AUTO_BACKUP_KEEP` (default 7, min 1).
    pub auto_backup_keep: usize,
    /// Free-space headroom required before a snapshot. Env: `RAG_AUTO_BACKUP_MIN_FREE_BYTES`.
    pub auto_backup_min_free_bytes: u64,
    /// Per-document link ceiling for graph extraction. Env: `RAG_MAX_LINKS_PER_DOC`.
    pub max_links_per_doc: usize,
    /// In-memory call-log ring size. Env: `RAG_CALL_LOG_CAPACITY`.
    pub call_log_capacity: usize,
    /// Sync node id. Env: `RAG_NODE_ID` (default `HOSTNAME`, then `primary`/`local`).
    pub sync_node_id: Option<String>,
    /// Primary to replicate from; `None` makes this node the primary. Env: `RAG_PRIMARY_URL`.
    pub sync_primary_url: Option<String>,
    /// Accept a plain `http://` primary that is not on loopback (the admin
    /// token then travels unencrypted). Env: `RAG_PRIMARY_ALLOW_HTTP` (default false).
    pub sync_primary_allow_http: bool,
    /// Bearer token sent to the primary. Env: `RAG_PRIMARY_TOKEN`.
    pub sync_primary_token: Option<Secret>,
    /// Checkpoint the store at start-up. Env: `RAG_CHECKPOINT_ON_START` (default true).
    pub checkpoint_on_start: bool,
    /// Serve only HTTP (no stdio MCP). Env: `RAG_HTTP_ONLY` (default false).
    pub http_only: bool,
    /// Mount streamable MCP at `/mcp` when HTTP is bound. Env: `RAG_MCP_HTTP` (default true).
    pub mcp_http: bool,
    /// Bearer tokens per HTTP role. Env: `RAG_HTTP_{READ,WRITE,SYNC,ADMIN}_TOKEN`.
    pub http_read_token: Option<Secret>,
    pub http_write_token: Option<Secret>,
    pub http_sync_token: Option<Secret>,
    pub http_admin_token: Option<Secret>,
    /// Default `gate` tool mode when the call sets none. Env: `RAG_GATE_MODE`
    /// (unset: `warn`).
    pub gate_mode: Option<String>,
    /// Raw `;`-separated watch roots; unset disables the watcher. Env: `RAG_WATCH_ROOTS`.
    /// Parsed and canonicalized by `watch::config_from_values` when the watcher starts.
    pub watch_roots: Option<String>,
    /// Raw watcher debounce in ms. Env: `RAG_WATCH_DEBOUNCE_MS`.
    pub watch_debounce_ms: Option<String>,
    /// Raw minimum seconds between watcher syncs. Env: `RAG_WATCH_MIN_SYNC_INTERVAL_SECS`.
    pub watch_min_sync_interval_secs: Option<String>,
}

/// Which tools are advertised and callable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolSurface {
    /// 34 compile-first tools (default; count-bounded by test).
    #[default]
    Spine,
    /// All registered tools.
    Full,
}

impl ToolSurface {
    /// Wire string for this tool surface (`spine` or `full`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spine => "spine",
            Self::Full => "full",
        }
    }
}

impl FromStr for ToolSurface {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "spine" | "default" | "core" => Ok(Self::Spine),
            "full" | "all" | "advanced" => Ok(Self::Full),
            other => Err(AppError::config(format!(
                "invalid RAG_TOOLS '{other}': expected 'spine' or 'full'"
            ))),
        }
    }
}

/// Parse `RAG_HTTP_BIND` like `127.0.0.1:7432` with an explicit remote-bind toggle.
pub fn parse_bind_with_allow_remote(
    raw: &str,
    allow_remote: bool,
) -> Result<Option<SocketAddr>, AppError> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let addr = s
        .parse::<SocketAddr>()
        .map_err(|e| AppError::config(format!("invalid RAG_HTTP_BIND '{s}': {e}")))?;
    if !addr.ip().is_loopback() && !allow_remote {
        return Err(AppError::config(format!(
            "RAG_HTTP_BIND '{s}' is not loopback; set RAG_HTTP_ALLOW_REMOTE=true to expose \
             authenticated HTTP/MCP on the network"
        )));
    }
    Ok(Some(addr))
}

/// Parse `RAG_HTTP_BIND` like `127.0.0.1:7432`. Empty / unset → None.
///
/// Non-loopback binds require `RAG_HTTP_ALLOW_REMOTE=1|true|yes|on`.
/// Startup additionally validates bearer credentials via `validate_security`.
pub fn parse_bind(raw: &str) -> Result<Option<SocketAddr>, AppError> {
    let allow = std::env::var("RAG_HTTP_ALLOW_REMOTE")
        .ok()
        .and_then(|v| crate::config::parse_env_truthy(&v))
        .unwrap_or(false);
    parse_bind_with_allow_remote(raw, allow)
}

impl Default for Config {
    /// Defaults matching empty-env `from_env` with the mock embedding provider.
    fn default() -> Self {
        use providers::LlmProviderKind;
        let llm_provider = LlmProviderKind::Ollama;
        Self {
            db_path: PathBuf::from("./rag.duckdb"),
            embedding_provider: EmbeddingProviderKind::Mock,
            embedding_base_url: "https://api.openai.com/v1".to_string(),
            embedding_api_key: Secret::default(),
            embedding_model: "text-embedding-3-small".to_string(),
            embedding_dims: 1536,
            chunk_size: 800,
            chunk_overlap: 120,
            code_chunking: CodeChunkingMode::Structural,
            default_top_k: 5,
            ingest_roots: Vec::new(),
            max_context_tokens: 4096,
            max_chunks_per_doc: 3,
            fts_stemmer: "porter".to_string(),
            default_search_mode: SearchMode::Vec,
            llm_provider,
            llm_base_url: llm_provider.default_base_url().to_string(),
            llm_model: llm_provider.default_model().to_string(),
            llm_api_key: Secret::default(),
            llm_enabled: true,
            llm_timeout_secs: 120,
            llm_max_tokens: 4096,
            maint_max_docs: limits::DEFAULT_MAX_DOCS,
            maint_near_dup_threshold: 0.92,
            tool_surface: ToolSurface::Spine,
            http_bind: None,
            wiki_require_if_match: false,
            document_revision_retention: 0,
            rerank_provider: providers::RerankProviderKind::Off,
            rerank_base_url: String::new(),
            rerank_api_key: String::new(),
            rerank_model: String::new(),
            rerank_top_n: 50,
            rerank_timeout_secs: 30,
            query_rewrite_variants: limits::DEFAULT_REWRITE_VARIANTS,
            query_rewrite_provider: None,
            query_rewrite_model: None,
            query_rewrite_cache_size: limits::DEFAULT_CACHE_SIZE,
            hyde_provider: None,
            hyde_model: None,
            hyde_cache_size: limits::DEFAULT_CACHE_SIZE,
            ingest_url_allow: Vec::new(),
            ingest_url_allow_private: false,
            ingest_url_timeout_secs: 30,
            ingest_url_max_bytes: 10 * 1024 * 1024,
            reembed_batch: 100,
            fts_stale_generation_threshold: 64,
            fts_maint_interval_secs: 300,
            http_allowed_hosts: None,
            http_allowed_origins: None,
            auto_sync_roots: Vec::new(),
            auto_sync_interval_secs: 3600,
            eval_history_path: None,
            sync_node_name: None,
            sync_interval_secs: 5,
            storage_backend: "duckdb".to_string(),
            vault_path: None,
            pid_file: None,
            wal_warn_bytes: DEFAULT_WAL_WARN_BYTES,
            startup_warn_ms: 30_000,
            auto_backup_dir: None,
            auto_backup_interval_secs: 86_400,
            auto_backup_keep: 7,
            auto_backup_min_free_bytes: DEFAULT_AUTO_BACKUP_MIN_FREE_BYTES,
            max_links_per_doc: crate::graph::DEFAULT_MAX_LINKS_PER_DOC,
            call_log_capacity: limits::DEFAULT_CAPACITY,
            sync_node_id: None,
            sync_primary_url: None,
            sync_primary_allow_http: false,
            sync_primary_token: None,
            checkpoint_on_start: true,
            http_only: false,
            mcp_http: true,
            http_read_token: None,
            http_write_token: None,
            http_sync_token: None,
            http_admin_token: None,
            gate_mode: None,
            watch_roots: None,
            watch_debounce_ms: None,
            watch_min_sync_interval_secs: None,
        }
    }
}

/// A credential held in `Config`. `Debug` prints `"***"` (or `""` when empty)
/// so a logged `Config` never reveals keys or tokens; use [`Secret::expose`]
/// at the one place that sends it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// The raw credential, for the request that needs it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// True when the secret holds no value.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() { "\"\"" } else { "\"***\"" })
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for Secret {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

/// Default `RAG_WAL_WARN_BYTES` (256 MiB).
pub const DEFAULT_WAL_WARN_BYTES: u64 = 256 * 1024 * 1024;
/// Default `RAG_AUTO_BACKUP_MIN_FREE_BYTES` (2 GiB).
pub const DEFAULT_AUTO_BACKUP_MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// `;`-separated directory list, trimmed, blanks dropped.
fn parse_auto_sync_roots(raw: &str) -> Vec<String> {
    raw.split(';')
        .map(str::trim)
        .filter(|root| !root.is_empty())
        .map(str::to_string)
        .collect()
}

impl Config {
    /// Shared baseline for unit and integration tests.
    ///
    /// Mock-friendly defaults: full MCP tool surface, `wiki_require_if_match = false`,
    /// local Ollama LLM placeholder key. Override with struct-update syntax, e.g.
    /// `Config { db_path, embedding_dims: 32, llm_enabled: false, ..Config::for_tests() }`.
    pub fn for_tests() -> Self {
        Self {
            llm_api_key: Secret::from("ollama"),
            tool_surface: ToolSurface::Full,
            wiki_require_if_match: false,
            ..Self::default()
        }
    }

    /// Load configuration from process environment.
    ///
    /// Defaults match SPEC (+ P0 env additions). Validates provider/API key, dims,
    /// chunk overlap, token/chunk caps, FTS stemmer, and search mode.
    pub fn from_env() -> Result<Self, AppError> {
        let db_path = env::var("RAG_DB_PATH")
            .unwrap_or_else(|_| "./rag.duckdb".to_string())
            .into();

        let provider_raw =
            env::var("RAG_EMBEDDING_PROVIDER").unwrap_or_else(|_| "mock".to_string());
        let embedding_provider = EmbeddingProviderKind::from_str(&provider_raw)?;

        let embedding_base_url =
            env::var("RAG_EMBEDDING_BASE_URL").unwrap_or_else(|_| match embedding_provider {
                EmbeddingProviderKind::Ollama => "http://127.0.0.1:11434".to_string(),
                _ => "https://api.openai.com/v1".to_string(),
            });

        let embedding_api_key = env::var("RAG_EMBEDDING_API_KEY").unwrap_or_else(|_| String::new());

        let embedding_model =
            env::var("RAG_EMBEDDING_MODEL").unwrap_or_else(|_| match embedding_provider {
                EmbeddingProviderKind::Ollama => "nomic-embed-text".to_string(),
                _ => "text-embedding-3-small".to_string(),
            });

        let dims_default = match embedding_provider {
            EmbeddingProviderKind::Ollama => "768",
            _ => "1536",
        };
        let embedding_dims = parse_usize("RAG_EMBEDDING_DIMS", dims_default)?;
        let chunk_size = parse_usize("RAG_CHUNK_SIZE", "800")?;
        let chunk_overlap = parse_usize("RAG_CHUNK_OVERLAP", "120")?;
        let code_chunking = env::var("RAG_CODE_CHUNKING")
            .unwrap_or_else(|_| "structural".to_string())
            .parse::<CodeChunkingMode>()?;
        let default_top_k = parse_usize("RAG_DEFAULT_TOP_K", "5")?;

        // Comma-separated; empty or unset refuses every file path.
        let ingest_roots = env::var_os("RAG_INGEST_ROOTS")
            .filter(|raw| !raw.is_empty())
            .map(|raw| crate::util::parse_ingest_roots(&raw))
            .unwrap_or_default();

        let max_context_tokens = parse_usize("RAG_MAX_CONTEXT_TOKENS", "4096")?;
        let max_chunks_per_doc = parse_usize("RAG_MAX_CHUNKS_PER_DOC", "3")?;

        let fts_stemmer = env::var("RAG_FTS_STEMMER").unwrap_or_else(|_| "porter".to_string());

        let mode_raw = env::var("RAG_DEFAULT_SEARCH_MODE").unwrap_or_else(|_| "vec".to_string());
        let default_search_mode = parse_search_mode(&mode_raw)?;

        // LLM providers: ollama | openai | codex | claude | kimi | deepseek | custom
        //   RAG_LLM_PROVIDER, RAG_LLM_BASE_URL, RAG_LLM_MODEL, RAG_LLM_API_KEY
        //   Fallbacks: OPENAI_API_KEY, ANTHROPIC_API_KEY, DEEPSEEK_API_KEY, MOONSHOT_API_KEY
        //   RAG_LLM_ENABLED, RAG_LLM_TIMEOUT_SECS, RAG_LLM_MAX_TOKENS
        //   RAG_MAINT_MAX_DOCS, RAG_MAINT_NEAR_DUP_THRESHOLD
        use providers::{LlmProviderKind, resolve_api_key};
        let llm_provider = env::var("RAG_LLM_PROVIDER")
            .unwrap_or_else(|_| "ollama".to_string())
            .parse::<LlmProviderKind>()?;
        let llm_base_url = env::var("RAG_LLM_BASE_URL")
            .unwrap_or_else(|_| llm_provider.default_base_url().to_string());
        let llm_model =
            env::var("RAG_LLM_MODEL").unwrap_or_else(|_| llm_provider.default_model().to_string());
        let llm_api_key_raw = env::var("RAG_LLM_API_KEY").unwrap_or_default();
        let llm_api_key = Secret::from(resolve_api_key(llm_provider, &llm_api_key_raw));
        let llm_enabled = parse_bool_env("RAG_LLM_ENABLED", true)?;
        let llm_timeout_secs = parse_u64("RAG_LLM_TIMEOUT_SECS", "120")?;
        let llm_max_tokens = parse_usize("RAG_LLM_MAX_TOKENS", "4096")?;
        let maint_max_docs = parse_usize("RAG_MAINT_MAX_DOCS", "50")?;
        let maint_near_dup_threshold = parse_f64("RAG_MAINT_NEAR_DUP_THRESHOLD", "0.92")?;
        let tool_surface = env::var("RAG_TOOLS")
            .unwrap_or_else(|_| "spine".to_string())
            .parse::<ToolSurface>()?;
        let http_bind = env::var("RAG_HTTP_BIND")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(ref b) = http_bind {
            parse_bind(b)?;
        }
        let wiki_require_if_match = parse_bool_env("RAG_WIKI_REQUIRE_IF_MATCH", false)?;
        let document_revision_retention = parse_usize("RAG_DOCUMENT_REVISION_RETENTION", "0")?;
        let http_allowed_hosts = env::var("RAG_HTTP_ALLOWED_HOSTS").ok();
        let http_allowed_origins = env::var("RAG_HTTP_ALLOWED_ORIGINS").ok();
        let auto_sync_roots = env::var("RAG_AUTO_SYNC_ROOTS")
            .map(|raw| parse_auto_sync_roots(&raw))
            .unwrap_or_default();
        let auto_sync_interval_secs = env::var("RAG_AUTO_SYNC_INTERVAL_SECS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_AUTO_SYNC_INTERVAL_SECS);
        let eval_history_path = env::var("RAG_EVAL_HISTORY")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from);
        let sync_node_name = env::var("RAG_NODE_NAME").ok();
        let sync_interval_secs = env::var("RAG_SYNC_INTERVAL_SECS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(5u64)
            .max(1);
        let non_blank_path = |name: &str| {
            env::var_os(name)
                .filter(|value| !value.to_string_lossy().trim().is_empty())
                .map(|value| PathBuf::from(value.to_string_lossy().trim()))
        };
        let parsed = |name: &str| {
            env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
        };
        let storage_backend =
            env::var("RAG_STORAGE_BACKEND").unwrap_or_else(|_| "duckdb".to_string());
        let vault_path = non_blank_path("RAG_VAULT_PATH");
        let pid_file = non_blank_path("RAG_PID_FILE");
        let wal_warn_bytes = parsed("RAG_WAL_WARN_BYTES")
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_WAL_WARN_BYTES);
        let startup_warn_ms = parsed("RAG_STARTUP_WARN_MS").unwrap_or(DEFAULT_STARTUP_WARN_MS);
        let auto_backup_dir = non_blank_path("RAG_AUTO_BACKUP_DIR");
        let auto_backup_interval_secs = parsed("RAG_AUTO_BACKUP_INTERVAL_SECS")
            .unwrap_or(DEFAULT_AUTO_BACKUP_INTERVAL_SECS)
            .max(1);
        let auto_backup_keep = env::var("RAG_AUTO_BACKUP_KEEP")
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(7)
            .max(1);
        let auto_backup_min_free_bytes = parsed("RAG_AUTO_BACKUP_MIN_FREE_BYTES")
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_AUTO_BACKUP_MIN_FREE_BYTES);
        let positive_usize = |name: &str, default: usize| {
            env::var(name)
                .ok()
                .and_then(|value| value.trim().parse::<usize>().ok())
                .filter(|value| *value > 0)
                .unwrap_or(default)
        };
        let max_links_per_doc = positive_usize(
            "RAG_MAX_LINKS_PER_DOC",
            crate::graph::DEFAULT_MAX_LINKS_PER_DOC,
        );
        let call_log_capacity = positive_usize("RAG_CALL_LOG_CAPACITY", limits::DEFAULT_CAPACITY);
        let sync_node_id = env::var("RAG_NODE_ID").ok();
        let sync_primary_url = env::var("RAG_PRIMARY_URL").ok();
        let sync_primary_allow_http = parse_bool_env("RAG_PRIMARY_ALLOW_HTTP", false)?;
        let sync_primary_token = env::var("RAG_PRIMARY_TOKEN").ok().map(Secret::from);
        // Lenient flags: an unparseable value keeps the default, as before.
        let lenient_flag = |name: &str, default: bool| {
            env::var(name)
                .ok()
                .and_then(|value| parse_env_truthy(&value))
                .unwrap_or(default)
        };
        let checkpoint_on_start = lenient_flag("RAG_CHECKPOINT_ON_START", true);
        let http_only = lenient_flag("RAG_HTTP_ONLY", false);
        let mcp_http = lenient_flag("RAG_MCP_HTTP", true);
        let token = |name: &str| -> Result<Option<Secret>, AppError> {
            match env::var(name) {
                Ok(value) => Ok(Some(Secret::from(value))),
                Err(env::VarError::NotPresent) => Ok(None),
                Err(_) => Err(AppError::invalid(format!("{name} must be valid UTF-8"))),
            }
        };
        let http_read_token = token("RAG_HTTP_READ_TOKEN")?;
        let http_write_token = token("RAG_HTTP_WRITE_TOKEN")?;
        let http_sync_token = token("RAG_HTTP_SYNC_TOKEN")?;
        let http_admin_token = token("RAG_HTTP_ADMIN_TOKEN")?;

        // Rerank stage (opt-in): RAG_RERANK_PROVIDER, RAG_RERANK_MODEL,
        // RAG_RERANK_BASE_URL, RAG_RERANK_API_KEY, RAG_RERANK_TOP_N,
        // RAG_RERANK_TIMEOUT_SECS. Default off = zero behavior change.
        let rerank_provider = env::var("RAG_RERANK_PROVIDER")
            .unwrap_or_else(|_| "off".to_string())
            .parse::<providers::RerankProviderKind>()?;
        let rerank_base_url =
            env::var("RAG_RERANK_BASE_URL").unwrap_or_else(|_| match rerank_provider {
                providers::RerankProviderKind::Ollama => "http://127.0.0.1:11434".to_string(),
                _ => String::new(),
            });
        let rerank_api_key = env::var("RAG_RERANK_API_KEY").unwrap_or_else(|_| String::new());
        let rerank_model = env::var("RAG_RERANK_MODEL").unwrap_or_else(|_| String::new());
        let rerank_top_n = parse_usize("RAG_RERANK_TOP_N", "50")?;
        let rerank_timeout_secs = parse_u64("RAG_RERANK_TIMEOUT_SECS", "30")?;

        // Server-side query transforms (opt-in per request): rewrite + HyDE.
        // Both reuse the active RAG_LLM_* chat provider unless overridden.
        let query_rewrite_variants = parse_usize("RAG_QUERY_REWRITE_VARIANTS", "3")?;
        let query_rewrite_provider = parse_optional_llm_provider("RAG_QUERY_REWRITE_PROVIDER")?;
        let query_rewrite_model = env::var("RAG_QUERY_REWRITE_MODEL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let query_rewrite_cache_size = parse_usize("RAG_QUERY_REWRITE_CACHE_SIZE", "256")?;
        let hyde_provider = parse_optional_llm_provider("RAG_HYDE_PROVIDER")?;
        let hyde_model = env::var("RAG_HYDE_MODEL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let hyde_cache_size = parse_usize("RAG_HYDE_CACHE_SIZE", "256")?;

        // Web ingestion (ingest_url): disabled unless RAG_INGEST_URL_ALLOW lists
        // host patterns; bounded by timeout + max response bytes.
        let ingest_url_allow = env::var("RAG_INGEST_URL_ALLOW")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_string)
            .collect();
        let ingest_url_allow_private = parse_bool_env("RAG_INGEST_URL_ALLOW_PRIVATE", false)?;
        let ingest_url_timeout_secs = parse_u64("RAG_INGEST_URL_TIMEOUT_SECS", "30")?;
        let ingest_url_max_bytes = parse_usize("RAG_INGEST_URL_MAX_BYTES", "10485760")?;

        // Resumable reembed migration batch bound (documents per run).
        let reembed_batch = parse_usize("RAG_REEMBED_BATCH", "100")?;
        let fts_stale_generation_threshold = parse_u64("RAG_FTS_STALE_GENERATION_THRESHOLD", "64")?;
        let fts_maint_interval_secs = parse_u64("RAG_FTS_MAINT_INTERVAL_SECS", "300")?;

        // Local Ollama / LM Studio accept dummy keys; fill empty for ollama or local openai-compat.
        let embedding_api_key = if embedding_api_key.trim().is_empty()
            && (embedding_provider == EmbeddingProviderKind::Ollama
                || (embedding_provider == EmbeddingProviderKind::OpenAi
                    && is_local_openai_base(&embedding_base_url)))
        {
            Secret::from("ollama")
        } else {
            Secret::from(embedding_api_key)
        };

        let config = Self {
            db_path,
            embedding_provider,
            embedding_base_url,
            embedding_api_key,
            embedding_model,
            embedding_dims,
            chunk_size,
            chunk_overlap,
            code_chunking,
            default_top_k,
            ingest_roots,
            max_context_tokens,
            max_chunks_per_doc,
            fts_stemmer,
            default_search_mode,
            llm_provider,
            llm_base_url,
            llm_model,
            llm_api_key,
            llm_enabled,
            llm_timeout_secs,
            llm_max_tokens,
            maint_max_docs,
            maint_near_dup_threshold,
            tool_surface,
            http_bind,
            wiki_require_if_match,
            document_revision_retention,
            rerank_provider,
            rerank_base_url,
            rerank_api_key,
            rerank_model,
            rerank_top_n,
            rerank_timeout_secs,
            query_rewrite_variants,
            query_rewrite_provider,
            query_rewrite_model,
            query_rewrite_cache_size,
            hyde_provider,
            hyde_model,
            hyde_cache_size,
            ingest_url_allow,
            ingest_url_allow_private,
            ingest_url_timeout_secs,
            ingest_url_max_bytes,
            reembed_batch,
            fts_stale_generation_threshold,
            fts_maint_interval_secs,
            http_allowed_hosts,
            http_allowed_origins,
            auto_sync_roots,
            auto_sync_interval_secs,
            eval_history_path,
            sync_node_name,
            sync_interval_secs,
            storage_backend,
            vault_path,
            pid_file,
            wal_warn_bytes,
            startup_warn_ms,
            auto_backup_dir,
            auto_backup_interval_secs,
            auto_backup_keep,
            auto_backup_min_free_bytes,
            max_links_per_doc,
            call_log_capacity,
            sync_node_id,
            sync_primary_url,
            sync_primary_allow_http,
            sync_primary_token,
            checkpoint_on_start,
            http_only,
            mcp_http,
            http_read_token,
            http_write_token,
            http_sync_token,
            http_admin_token,
            gate_mode: env::var("RAG_GATE_MODE").ok(),
            watch_roots: env::var("RAG_WATCH_ROOTS").ok(),
            watch_debounce_ms: env::var("RAG_WATCH_DEBOUNCE_MS").ok(),
            watch_min_sync_interval_secs: env::var("RAG_WATCH_MIN_SYNC_INTERVAL_SECS").ok(),
        };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), AppError> {
        if self.embedding_dims == 0 {
            return Err(AppError::config(
                "RAG_EMBEDDING_DIMS must be greater than 0",
            ));
        }

        if self.chunk_overlap >= self.chunk_size {
            return Err(AppError::config(format!(
                "RAG_CHUNK_OVERLAP ({}) must be less than RAG_CHUNK_SIZE ({})",
                self.chunk_overlap, self.chunk_size
            )));
        }

        if self.default_top_k == 0 {
            return Err(AppError::config("RAG_DEFAULT_TOP_K must be greater than 0"));
        }

        if self.max_context_tokens == 0 {
            return Err(AppError::config(
                "RAG_MAX_CONTEXT_TOKENS must be greater than 0",
            ));
        }

        if self.max_chunks_per_doc == 0 {
            return Err(AppError::config(
                "RAG_MAX_CHUNKS_PER_DOC must be greater than 0",
            ));
        }

        let stemmer = self.fts_stemmer.trim();
        if stemmer.is_empty() {
            return Err(AppError::config(
                "RAG_FTS_STEMMER must be non-empty (use a language name or 'none')",
            ));
        }

        if self.embedding_provider == EmbeddingProviderKind::OpenAi
            && self.embedding_api_key.expose().trim().is_empty()
            && !is_local_openai_base(&self.embedding_base_url)
        {
            return Err(AppError::config(
                "RAG_EMBEDDING_API_KEY is required when RAG_EMBEDDING_PROVIDER=openai \
                 (except local Ollama/LM Studio base URLs)",
            ));
        }

        if self.embedding_provider == EmbeddingProviderKind::Ollama {
            if self.embedding_base_url.trim().is_empty() {
                return Err(AppError::config(
                    "RAG_EMBEDDING_BASE_URL must be non-empty when \
                     RAG_EMBEDDING_PROVIDER=ollama",
                ));
            }
            if self.embedding_model.trim().is_empty() {
                return Err(AppError::config(
                    "RAG_EMBEDDING_MODEL must be non-empty when \
                     RAG_EMBEDDING_PROVIDER=ollama",
                ));
            }
        }

        if self.llm_enabled {
            if self.llm_base_url.trim().is_empty() {
                return Err(AppError::config(
                    "RAG_LLM_BASE_URL must be non-empty when RAG_LLM_ENABLED=true",
                ));
            }
            if self.llm_model.trim().is_empty() {
                return Err(AppError::config(
                    "RAG_LLM_MODEL must be non-empty when RAG_LLM_ENABLED=true",
                ));
            }
            if !self.llm_provider.allows_empty_api_key()
                && self.llm_api_key.expose().trim().is_empty()
            {
                return Err(AppError::config(format!(
                    "RAG_LLM_API_KEY (or provider key env) required when RAG_LLM_PROVIDER={}",
                    self.llm_provider.as_str()
                )));
            }
        }

        if self.llm_timeout_secs == 0 {
            return Err(AppError::config(
                "RAG_LLM_TIMEOUT_SECS must be greater than 0",
            ));
        }

        if self.llm_max_tokens == 0 {
            return Err(AppError::config(
                "RAG_LLM_MAX_TOKENS must be greater than 0",
            ));
        }

        if self.maint_max_docs == 0 {
            return Err(AppError::config(
                "RAG_MAINT_MAX_DOCS must be greater than 0",
            ));
        }

        if !(self.maint_near_dup_threshold > 0.0 && self.maint_near_dup_threshold <= 1.0) {
            return Err(AppError::config(format!(
                "RAG_MAINT_NEAR_DUP_THRESHOLD ({}) must be in (0, 1]",
                self.maint_near_dup_threshold
            )));
        }

        for root in &self.ingest_roots {
            if root.as_os_str().is_empty() {
                return Err(AppError::config(
                    "RAG_INGEST_ROOTS contains an empty path entry",
                ));
            }
        }

        if let Some(primary) = self.sync_primary_url.as_deref()
            && !self.sync_primary_allow_http
            && !primary_url_is_encrypted_or_loopback(primary)
        {
            return Err(AppError::config(
                "RAG_PRIMARY_URL must use https:// unless the primary is on loopback: the \
                 replica sends the primary's admin token with every request. Put TLS in front \
                 of the primary, or set RAG_PRIMARY_ALLOW_HTTP=true on a trusted network",
            ));
        }

        for pattern in &self.ingest_url_allow {
            let pattern = pattern.trim();
            if pattern.is_empty()
                || pattern.contains('/')
                || pattern.chars().any(char::is_whitespace)
            {
                return Err(AppError::config(format!(
                    "RAG_INGEST_URL_ALLOW entry '{pattern}' must be a bare host pattern (no scheme, path, or whitespace)"
                )));
            }
        }
        if self.ingest_url_timeout_secs == 0 {
            return Err(AppError::config(
                "RAG_INGEST_URL_TIMEOUT_SECS must be greater than 0",
            ));
        }
        if self.ingest_url_max_bytes == 0 {
            return Err(AppError::config(
                "RAG_INGEST_URL_MAX_BYTES must be greater than 0",
            ));
        }
        if self.reembed_batch == 0 {
            return Err(AppError::config("RAG_REEMBED_BATCH must be greater than 0"));
        }

        use providers::RerankProviderKind;
        if self.rerank_provider != RerankProviderKind::Off {
            if self.rerank_top_n == 0 || self.rerank_top_n > limits::MAX_TOP_K {
                return Err(AppError::config(format!(
                    "RAG_RERANK_TOP_N ({}) must be in 1..={}",
                    self.rerank_top_n,
                    limits::MAX_TOP_K
                )));
            }
            if self.rerank_timeout_secs == 0 {
                return Err(AppError::config(
                    "RAG_RERANK_TIMEOUT_SECS must be greater than 0",
                ));
            }
            match self.rerank_provider {
                RerankProviderKind::Mock => {}
                RerankProviderKind::OpenAiCompat | RerankProviderKind::Ollama => {
                    if self.rerank_base_url.trim().is_empty() {
                        return Err(AppError::config(format!(
                            "RAG_RERANK_BASE_URL must be non-empty when RAG_RERANK_PROVIDER={}",
                            self.rerank_provider.as_str()
                        )));
                    }
                    if self.rerank_model.trim().is_empty() {
                        return Err(AppError::config(format!(
                            "RAG_RERANK_MODEL must be non-empty when RAG_RERANK_PROVIDER={}",
                            self.rerank_provider.as_str()
                        )));
                    }
                }
                RerankProviderKind::Off => unreachable!(),
            }
        }

        if self.query_rewrite_variants == 0
            || self.query_rewrite_variants > limits::MAX_REWRITE_VARIANTS
        {
            return Err(AppError::config(format!(
                "RAG_QUERY_REWRITE_VARIANTS ({}) must be in 1..={}",
                self.query_rewrite_variants,
                limits::MAX_REWRITE_VARIANTS
            )));
        }

        Ok(())
    }
}

/// Parse an optional LLM provider override env var (unset/empty → `None`).
fn parse_optional_llm_provider(var: &str) -> Result<Option<providers::LlmProviderKind>, AppError> {
    match env::var(var) {
        Err(_) => Ok(None),
        Ok(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                trimmed.parse::<providers::LlmProviderKind>().map(Some)
            }
        }
    }
}

fn is_local_openai_base(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    u.contains("127.0.0.1")
        || u.contains("localhost")
        || u.contains("0.0.0.0")
        || u.contains(":11434")
        || u.contains(":1234")
}

/// Parse env-style truthy/falsey tokens: `1`/`true`/`yes`/`on` → true,
/// `0`/`false`/`no`/`off` → false. Trim + ASCII case-insensitive.
/// Unrecognized values return `None` (callers choose error vs default vs deny).
///
/// Single owner for `RAG_WIKI_REQUIRE_IF_MATCH`, `RAG_LLM_ENABLED`,
/// `RAG_HTTP_ALLOW_REMOTE`, and similar flags.
pub fn parse_env_truthy(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Read a bool env var. Unset → `default`. Known tokens → value. Other → error.
/// True for an `https://` URL, or an `http://` URL whose host is loopback.
fn primary_url_is_encrypted_or_loopback(url: &str) -> bool {
    let url = url.trim();
    let scheme_is = |scheme: &str| {
        url.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    };
    if scheme_is("https://") {
        return true;
    }
    if !scheme_is("http://") {
        return false;
    }
    let authority = url["http://".len()..]
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let host_port = authority.rsplit('@').next().unwrap_or_default();
    let host = match host_port.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
        None => host_port.split(':').next().unwrap_or_default(),
    };
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn parse_bool_env(var: &str, default: bool) -> Result<bool, AppError> {
    match env::var(var) {
        Err(_) => Ok(default),
        Ok(raw) => parse_env_truthy(&raw).ok_or_else(|| {
            AppError::config(format!(
                "invalid {var} value '{}': expected true/false",
                raw.trim()
            ))
        }),
    }
}

fn parse_usize(var: &str, default: &str) -> Result<usize, AppError> {
    let raw = env::var(var).unwrap_or_else(|_| default.to_string());
    raw.trim().parse::<usize>().map_err(|_| {
        AppError::config(format!(
            "invalid {var} value '{raw}': expected a non-negative integer"
        ))
    })
}

fn parse_u64(var: &str, default: &str) -> Result<u64, AppError> {
    let raw = env::var(var).unwrap_or_else(|_| default.to_string());
    raw.trim().parse::<u64>().map_err(|_| {
        AppError::config(format!(
            "invalid {var} value '{raw}': expected a non-negative integer"
        ))
    })
}

fn parse_f64(var: &str, default: &str) -> Result<f64, AppError> {
    let raw = env::var(var).unwrap_or_else(|_| default.to_string());
    raw.trim().parse::<f64>().map_err(|_| {
        AppError::config(format!(
            "invalid {var} value '{raw}': expected a floating-point number"
        ))
    })
}

/// Parse `RAG_DEFAULT_SEARCH_MODE`: `vec` | `lex` | `hybrid` (case-insensitive).
fn parse_search_mode(raw: &str) -> Result<SearchMode, AppError> {
    SearchMode::parse(raw)
        .map_err(|e| AppError::config(format!("invalid RAG_DEFAULT_SEARCH_MODE: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn provider_from_str() {
        assert_eq!(
            EmbeddingProviderKind::from_str("mock").unwrap(),
            EmbeddingProviderKind::Mock
        );
        assert_eq!(
            EmbeddingProviderKind::from_str("OpenAI").unwrap(),
            EmbeddingProviderKind::OpenAi
        );
        assert_eq!(
            EmbeddingProviderKind::from_str("openai_compat").unwrap(),
            EmbeddingProviderKind::OpenAi
        );
        assert_eq!(
            EmbeddingProviderKind::from_str("ollama").unwrap(),
            EmbeddingProviderKind::Ollama
        );
        assert_eq!(EmbeddingProviderKind::Ollama.as_str(), "ollama");
        assert!(EmbeddingProviderKind::from_str("foo").is_err());
    }

    #[test]
    fn search_mode_parse() {
        assert_eq!(parse_search_mode("vec").unwrap(), SearchMode::Vec);
        assert_eq!(parse_search_mode("LEX").unwrap(), SearchMode::Lex);
        assert_eq!(parse_search_mode(" Hybrid ").unwrap(), SearchMode::Hybrid);
        assert!(parse_search_mode("bm25").is_err());
    }

    #[test]
    fn parse_env_truthy_tokens() {
        for t in ["1", "true", "TRUE", "yes", "on", " Yes ", "On"] {
            assert_eq!(parse_env_truthy(t), Some(true), "truthy {t:?}");
        }
        for t in ["0", "false", "FALSE", "no", "off", " No ", "Off"] {
            assert_eq!(parse_env_truthy(t), Some(false), "falsey {t:?}");
        }
        for t in ["", "maybe", "2", "enabled"] {
            assert_eq!(parse_env_truthy(t), None, "unknown {t:?}");
        }
    }

    #[test]
    fn ingest_roots_comma_split_via_util() {
        let roots = crate::util::parse_ingest_roots(OsStr::new("/vault, ./notes ,/tmp/wiki"));
        assert_eq!(
            roots,
            vec![
                PathBuf::from("/vault"),
                PathBuf::from("./notes"),
                PathBuf::from("/tmp/wiki"),
            ]
        );
        assert!(crate::util::parse_ingest_roots(OsStr::new("")).is_empty());
    }

    #[test]
    fn primary_url_needs_https_unless_loopback_or_opted_out() {
        let with_primary = |url: &str, allow_http: bool| Config {
            sync_primary_url: Some(url.into()),
            sync_primary_allow_http: allow_http,
            ..sample_config()
        };
        for accepted in [
            "https://main.example:7432",
            "HTTPS://main.example",
            "http://127.0.0.1:7432",
            "http://localhost:7432/",
            "http://[::1]:7432",
        ] {
            assert!(
                with_primary(accepted, false).validate().is_ok(),
                "{accepted}"
            );
        }
        for refused in [
            "http://main.example:7432",
            "http://192.168.1.10:7432",
            "http://localhost.evil.example:7432",
            "http://127.0.0.1@main.example:7432",
            "main.example:7432",
            "ftp://main.example",
        ] {
            let error = with_primary(refused, false).validate().expect_err(refused);
            assert!(
                error.to_string().contains("RAG_PRIMARY_ALLOW_HTTP"),
                "{error}"
            );
            assert!(with_primary(refused, true).validate().is_ok(), "{refused}");
        }
        assert!(sample_config().validate().is_ok());
    }

    #[test]
    fn validate_rejects_zero_caps() {
        let mut cfg = sample_config();
        cfg.max_context_tokens = 0;
        assert!(cfg.validate().is_err());

        let mut cfg = sample_config();
        cfg.max_chunks_per_doc = 0;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_rejects_llm_and_maint_bounds() {
        let mut cfg = sample_config();
        cfg.llm_timeout_secs = 0;
        assert!(cfg.validate().is_err());

        let mut cfg = sample_config();
        cfg.llm_max_tokens = 0;
        assert!(cfg.validate().is_err());

        let mut cfg = sample_config();
        cfg.maint_max_docs = 0;
        assert!(cfg.validate().is_err());

        let mut cfg = sample_config();
        cfg.maint_near_dup_threshold = 0.0;
        assert!(cfg.validate().is_err());

        let mut cfg = sample_config();
        cfg.maint_near_dup_threshold = 1.5;
        assert!(cfg.validate().is_err());

        let mut cfg = sample_config();
        cfg.maint_near_dup_threshold = 1.0;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn validate_rejects_empty_stemmer() {
        let mut cfg = sample_config();
        cfg.fts_stemmer = "   ".to_string();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_accepts_none_stemmer_and_roots() {
        let mut cfg = sample_config();
        cfg.fts_stemmer = "none".to_string();
        cfg.ingest_roots = vec![PathBuf::from("/allowed")];
        cfg.default_search_mode = SearchMode::Hybrid;
        assert!(cfg.validate().is_ok());
    }

    fn sample_config() -> Config {
        Config::for_tests()
    }

    #[test]
    fn for_tests_baseline_validates_and_disables_wiki_cas() {
        let cfg = Config::for_tests();
        assert!(cfg.validate().is_ok());
        assert!(!cfg.wiki_require_if_match);
        assert_eq!(cfg.document_revision_retention, 0);
        assert_eq!(cfg.tool_surface, ToolSurface::Full);
        assert_eq!(cfg.embedding_provider, EmbeddingProviderKind::Mock);
    }

    #[test]
    fn default_matches_empty_env_shape() {
        let cfg = Config::default();
        assert_eq!(cfg.embedding_provider, EmbeddingProviderKind::Mock);
        assert_eq!(cfg.embedding_dims, 1536);
        assert_eq!(cfg.tool_surface, ToolSurface::Spine);
        assert!(!cfg.wiki_require_if_match);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn auto_sync_roots_split_on_semicolons_and_drop_blanks() {
        assert_eq!(
            super::parse_auto_sync_roots(" /a ; ;/b;"),
            vec!["/a".to_string(), "/b".to_string()]
        );
        assert!(super::parse_auto_sync_roots("  ").is_empty());
    }

    #[test]
    fn secrets_are_redacted_in_config_debug() {
        let config = super::Config {
            llm_api_key: "sk-live-123".into(),
            sync_primary_token: Some("tok-456".into()),
            ..super::Config::for_tests()
        };
        let printed = format!("{config:?}");
        assert!(
            !printed.contains("sk-live-123") && !printed.contains("tok-456"),
            "{printed}"
        );
        assert_eq!(config.llm_api_key.expose(), "sk-live-123");
    }
}
