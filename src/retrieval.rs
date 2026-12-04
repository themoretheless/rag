//! Transport-independent retrieval use cases shared by MCP and HTTP adapters.

use serde::Serialize;

use crate::config::Config;
use crate::db::Store;
use crate::db::search::{
    ContextExpansion, DEFAULT_RRF_K, DiversityMode, MAX_QUERY_CHARS, MAX_TOP_K, SearchQuery,
    acquire_corpus_search_guard, attach_context, fuse_rrf_many, search_with_corpus_guard,
};
use crate::embeddings::{EmbeddingProvider, l2_normalize};
use crate::error::AppError;
use crate::models::{Document, SearchHit, SearchMode};
use crate::search_pack::{PackedContext, pack_hits};
use crate::util::{non_blank, trimmed_non_blank};

pub const MAX_MULTI_GET_DOCUMENTS: usize = 100;
pub use crate::db::search::MAX_NEIGHBOR_RADIUS;
/// Default number of text-only chunks returned by an explicit `include_chunks` read.
pub const DEFAULT_INCLUDED_CHUNKS: usize = 100;
/// Hard per-document cap for text-only chunks returned by document reads.
pub const MAX_INCLUDED_CHUNKS: usize = 500;
/// Hard aggregate chunk-content budget for one document or multi-get response.
pub const MAX_INCLUDED_CHUNK_CONTENT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct SearchCommand {
    pub query: String,
    pub mode: Option<String>,
    pub default_mode: SearchMode,
    pub top_k: Option<usize>,
    pub default_top_k: usize,
    pub document_id: Option<String>,
    pub wing: Option<String>,
    pub room: Option<String>,
    pub layer: Option<String>,
    pub source_file: Option<String>,
    pub include_archived: bool,
    pub min_score: Option<f32>,
    pub diversity: Option<String>,
    pub group_by: Option<String>,
    pub recency_half_life_days: Option<f64>,
    pub max_context_tokens: Option<usize>,
    pub max_chunks_per_document: Option<usize>,
    pub context_expansion: Option<String>,
    pub neighbor_chunks: Option<usize>,
    pub timeout_ms: Option<u64>,
    pub fts_stemmer: String,
    /// RRF constant for hybrid fusion; `None` keeps [`crate::db::search::DEFAULT_RRF_K`].
    pub rrf_k: Option<f32>,
    /// When true and a rerank provider is configured, rerank the candidate pool
    /// (see `RAG_RERANK_*`). Default false: zero behavior change.
    pub rerank: Option<bool>,
    /// When true, the server asks the configured chat LLM for query variants
    /// and fuses per-variant searches with RRF (see `RAG_QUERY_REWRITE_*`).
    /// LLM errors fall back to plain search. Default false.
    pub rewrite: Option<bool>,
    /// When true, the server embeds an LLM-written hypothetical answer passage
    /// and fuses it as an extra dense query leg (see `RAG_HYDE_*`). Only
    /// meaningful for vec/hybrid modes; LLM errors fall back to plain search.
    /// Default false.
    pub hyde: Option<bool>,
}

/// Transport-neutral search input: what a caller sent, before defaults.
///
/// [`SearchRequest::into_command`] is the single place that drops blank
/// strings and applies the configured defaults, so MCP and HTTP resolve the
/// same request to the same [`SearchCommand`].
#[derive(Debug, Clone, Default)]
pub struct SearchRequest {
    pub query: String,
    pub mode: Option<String>,
    pub top_k: Option<usize>,
    pub document_id: Option<String>,
    pub wing: Option<String>,
    pub room: Option<String>,
    pub layer: Option<String>,
    pub source_file: Option<String>,
    pub include_archived: bool,
    pub min_score: Option<f32>,
    pub diversity: Option<String>,
    pub group_by: Option<String>,
    pub recency_half_life_days: Option<f64>,
    pub max_context_tokens: Option<usize>,
    pub max_chunks_per_document: Option<usize>,
    pub context_expansion: Option<String>,
    pub neighbor_chunks: Option<usize>,
    pub timeout_ms: Option<u64>,
    pub rrf_k: Option<f32>,
    pub rerank: Option<bool>,
    pub rewrite: Option<bool>,
    pub hyde: Option<bool>,
}

/// Search deadline when the caller does not set one.
pub const DEFAULT_SEARCH_TIMEOUT_MS: u64 = 5_000;

impl SearchRequest {
    /// Resolve this transport request into a [`SearchCommand`]: blank strings
    /// become `None` and config defaults are attached.
    pub fn into_command(self, config: &Config) -> SearchCommand {
        SearchCommand {
            query: self.query,
            mode: non_blank(self.mode),
            default_mode: config.default_search_mode,
            top_k: self.top_k,
            default_top_k: config.default_top_k,
            document_id: non_blank(self.document_id),
            wing: non_blank(self.wing),
            room: non_blank(self.room),
            layer: non_blank(self.layer),
            source_file: non_blank(self.source_file),
            include_archived: self.include_archived,
            min_score: self.min_score,
            diversity: non_blank(self.diversity),
            group_by: non_blank(self.group_by),
            recency_half_life_days: self.recency_half_life_days,
            max_context_tokens: self.max_context_tokens.or(Some(config.max_context_tokens)),
            max_chunks_per_document: self
                .max_chunks_per_document
                .or(Some(config.max_chunks_per_doc)),
            context_expansion: non_blank(self.context_expansion),
            neighbor_chunks: self.neighbor_chunks,
            timeout_ms: self.timeout_ms.or(Some(DEFAULT_SEARCH_TIMEOUT_MS)),
            fts_stemmer: config.fts_stemmer.clone(),
            rrf_k: self.rrf_k,
            rerank: self.rerank,
            rewrite: self.rewrite,
            hyde: self.hyde,
        }
    }
}

/// Run one search command (mode resolution, embedding, retrieval) within
/// its time budget and return the ranked hits.
pub async fn execute_search(
    store: &Store,
    embedder: &dyn EmbeddingProvider,
    config: &Config,
    command: SearchCommand,
) -> Result<Vec<SearchHit>, AppError> {
    execute_search_with_llm(store, embedder, config, command, None).await
}

/// Upper bound on queries fused by one `multi_query_search`.
pub const MAX_MULTI_QUERIES: usize = 16;

/// Original query plus caller-supplied rewrites, fused with RRF.
#[derive(Debug, Clone, Default)]
pub struct MultiQuerySearchCommand {
    pub queries: Vec<String>,
    pub top_k: Option<usize>,
    pub mode: Option<String>,
    pub wing: Option<String>,
    pub room: Option<String>,
    pub layer: Option<String>,
    pub source_file: Option<String>,
    pub timeout_ms: Option<u64>,
}

/// Run every query under one corpus read guard and fuse the ranked lists.
///
/// All query texts are embedded in a single provider call. No rewrite is
/// generated here; the caller supplies the variants.
pub async fn multi_query_search(
    store: &Store,
    embedder: &dyn EmbeddingProvider,
    config: &Config,
    command: MultiQuerySearchCommand,
) -> Result<Vec<SearchHit>, AppError> {
    if command.queries.is_empty() || command.queries.len() > MAX_MULTI_QUERIES {
        return Err(AppError::invalid(format!(
            "queries must contain 1..={MAX_MULTI_QUERIES} entries"
        )));
    }
    let top_k = command.top_k.unwrap_or(config.default_top_k);
    let mode = resolve_search_mode(command.mode.as_deref(), config.default_search_mode)?;
    let started = std::time::Instant::now();
    let budget = std::time::Duration::from_millis(
        command
            .timeout_ms
            .unwrap_or(DEFAULT_SEARCH_TIMEOUT_MS)
            .max(1),
    );
    let corpus_guard = acquire_corpus_search_guard(store, mode)?;
    let embeddings = if mode.needs_embedding() {
        crate::util::blocking_section(|| {
            store
                .embedding_manifest()
                .ensure_embedding_manifest(config)?;
            store
                .embedding_manifest()
                .require_embedding_manifest_match(config)
        })?;
        // The corpus guard is held: a stalled provider must not hold it too.
        let vectors = tokio::time::timeout(
            budget,
            crate::embeddings::embed_exact(embedder, &command.queries),
        )
        .await
        .map_err(|_| AppError::timeout("search timeout budget exceeded during embedding"))??;
        vectors.into_iter().map(Some).collect()
    } else {
        vec![None; command.queries.len()]
    };
    let wing = non_blank(command.wing);
    let room = non_blank(command.room);
    let layer = non_blank(command.layer);
    let source_file = non_blank(command.source_file);
    let mut queries: Vec<SearchQuery> = command
        .queries
        .into_iter()
        .zip(embeddings)
        .map(|(text, embedding)| SearchQuery {
            mode,
            top_k,
            query_text: Some(text),
            query_embedding: embedding,
            wing: wing.clone(),
            room: room.clone(),
            layer: layer.clone(),
            source_file: source_file.clone(),
            timeout_ms: None,
            fts_stemmer: config.fts_stemmer.clone(),
            ..SearchQuery::default()
        })
        .collect();
    // All retrievals run on the blocking pool under the one read guard.
    let search_store = store.clone();
    let lists = crate::util::run_blocking("multi_query_search", move || {
        let mut lists = Vec::with_capacity(queries.len());
        for query in &mut queries {
            let remaining_ms = budget
                .checked_sub(started.elapsed())
                .filter(|v| !v.is_zero())
                .ok_or_else(|| {
                    AppError::timeout("search timeout budget exceeded before retrieval")
                })?
                .as_millis()
                .max(1)
                .min(u64::MAX as u128) as u64;
            query.timeout_ms = Some(remaining_ms);
            lists.push(search_with_corpus_guard(
                &search_store,
                query,
                &corpus_guard,
            )?);
        }
        Ok(lists)
    })
    .await?;
    Ok(fuse_rrf_many(&lists, DEFAULT_RRF_K, top_k))
}

/// Resolve the search mode and build the [`SearchQuery`] (embedding the
/// query when the mode needs a vector) without running it.
pub async fn prepare_search(
    embedder: &dyn EmbeddingProvider,
    command: SearchCommand,
) -> Result<SearchQuery, AppError> {
    let mode = resolve_search_mode(command.mode.as_deref(), command.default_mode)?;
    prepare_search_with_mode(embedder, command, mode).await
}

/// Parse the requested mode; blank or absent falls back to `default_mode`.
pub(crate) fn resolve_search_mode(
    requested: Option<&str>,
    default_mode: SearchMode,
) -> Result<SearchMode, AppError> {
    match requested.map(str::trim).filter(|mode| !mode.is_empty()) {
        Some(raw) => SearchMode::parse(raw).map_err(AppError::config),
        None => Ok(default_mode),
    }
}

async fn prepare_search_with_mode(
    embedder: &dyn EmbeddingProvider,
    command: SearchCommand,
    mode: SearchMode,
) -> Result<SearchQuery, AppError> {
    let text = command.query.trim();
    if text.is_empty() {
        return Err(AppError::invalid("search query must not be empty"));
    }
    if text.chars().count() > MAX_QUERY_CHARS {
        return Err(AppError::invalid(format!(
            "query exceeds {MAX_QUERY_CHARS} characters"
        )));
    }
    let mut diversity = command
        .diversity
        .as_deref()
        .map(DiversityMode::parse)
        .transpose()?;
    if let Some(group_by) = command
        .group_by
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        match group_by.to_ascii_lowercase().as_str() {
            "document" | "document_id" => diversity = Some(DiversityMode::CollapseByDocument),
            "none" => {}
            other => {
                return Err(AppError::invalid(format!(
                    "invalid group_by '{other}': expected document or none"
                )));
            }
        }
    }
    if command
        .recency_half_life_days
        .is_some_and(|days| !days.is_finite() || days <= 0.0)
    {
        return Err(AppError::invalid(
            "recency_half_life_days must be finite and greater than zero",
        ));
    }
    let context_expansion = command
        .context_expansion
        .as_deref()
        .map(ContextExpansion::parse)
        .transpose()?;
    if command.rrf_k.is_some_and(|k| !k.is_finite() || k <= 0.0) {
        return Err(AppError::invalid(
            "rrf_k must be finite and greater than zero",
        ));
    }
    let embed_started = std::time::Instant::now();
    let query_embedding = if matches!(mode, SearchMode::Vec | SearchMode::Hybrid) {
        embedder
            .embed(&[text.to_owned()])
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| AppError::embeddings("embedder returned no vector"))
            .map(Some)?
    } else {
        None
    };
    let embed_ms = query_embedding
        .as_ref()
        .map(|_| embed_started.elapsed().as_secs_f64() * 1_000.0);
    Ok(SearchQuery {
        mode,
        top_k: command.top_k.unwrap_or(command.default_top_k),
        query_text: Some(text.to_owned()),
        query_embedding,
        document_id: trimmed_non_blank(command.document_id),
        wing: trimmed_non_blank(command.wing),
        room: trimmed_non_blank(command.room),
        layer: trimmed_non_blank(command.layer),
        source_file: trimmed_non_blank(command.source_file),
        include_archived: command.include_archived,
        min_score: command.min_score,
        diversity,
        max_chunks_per_document: command.max_chunks_per_document,
        recency_half_life_days: command.recency_half_life_days,
        max_context_tokens: command.max_context_tokens,
        context_expansion,
        neighbor_chunks: command.neighbor_chunks.unwrap_or(1),
        timeout_ms: command.timeout_ms.or(Some(5_000)),
        fts_stemmer: command.fts_stemmer,
        rrf_k: command.rrf_k.unwrap_or(DEFAULT_RRF_K),
        embed_ms,
        ..SearchQuery::default()
    })
}

#[derive(Debug, Serialize)]
pub struct DocumentWithChunks {
    pub document: Document,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunks: Option<Vec<ChunkText>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunks_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunks_truncated: Option<bool>,
}

pub use crate::db::chunk_text::ChunkText;
use crate::db::chunk_text::{ChunkTextPage, chunk_text_page};

#[derive(Debug, Serialize)]
pub struct MultiGetResult {
    pub documents: Vec<DocumentWithChunks>,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SimilarDocumentsQuery {
    pub document_id: String,
    pub top_k: usize,
    pub wing: Option<String>,
    pub room: Option<String>,
    pub fts_stemmer: String,
}

/// Load one document by id, optionally with a bounded page of its chunks.
pub fn get_document(
    store: &Store,
    document_id: &str,
    include_chunks: bool,
    chunk_limit: Option<usize>,
) -> Result<DocumentWithChunks, AppError> {
    let document_id = document_id.trim();
    let document = store
        .documents()
        .get_document(document_id)?
        .ok_or_else(|| AppError::not_found(format!("document not found: {document_id}")))?;
    document_with_chunks(store, document, include_chunks, chunk_limit)
}

/// Attach a bounded page of chunk text to an already loaded document when
/// `include_chunks` is set.
pub(crate) fn document_with_chunks(
    store: &Store,
    document: Document,
    include_chunks: bool,
    chunk_limit: Option<usize>,
) -> Result<DocumentWithChunks, AppError> {
    let page = include_chunks
        .then(|| {
            list_chunk_text_page(
                store,
                &document.id,
                included_chunk_limit(chunk_limit),
                MAX_INCLUDED_CHUNK_CONTENT_BYTES,
            )
        })
        .transpose()?;
    Ok(with_chunk_page(document, page))
}

/// Load up to `MAX_MULTI_GET_DOCUMENTS` documents by id, reporting ids that
/// were not found.
pub fn multi_get(
    store: &Store,
    document_ids: Vec<String>,
    include_chunks: bool,
    chunk_limit: Option<usize>,
) -> Result<MultiGetResult, AppError> {
    if document_ids.is_empty() || document_ids.len() > MAX_MULTI_GET_DOCUMENTS {
        return Err(AppError::invalid(format!(
            "document_ids must contain 1..={MAX_MULTI_GET_DOCUMENTS} ids"
        )));
    }

    let mut documents = Vec::with_capacity(document_ids.len());
    let mut missing = Vec::new();
    let chunk_limit = included_chunk_limit(chunk_limit);
    let mut remaining_chunk_bytes = MAX_INCLUDED_CHUNK_CONTENT_BYTES;
    for requested_id in document_ids {
        let document_id = requested_id.trim();
        let Some(document) = store.documents().get_document(document_id)? else {
            missing.push(requested_id);
            continue;
        };
        let page = include_chunks
            .then(|| list_chunk_text_page(store, &document.id, chunk_limit, remaining_chunk_bytes))
            .transpose()?;
        if let Some(page) = &page {
            remaining_chunk_bytes = remaining_chunk_bytes.saturating_sub(page.content_bytes);
        }
        documents.push(with_chunk_page(document, page));
    }
    Ok(MultiGetResult { documents, missing })
}

fn included_chunk_limit(requested: Option<usize>) -> usize {
    requested
        .unwrap_or(DEFAULT_INCLUDED_CHUNKS)
        .clamp(1, MAX_INCLUDED_CHUNKS)
}

fn with_chunk_page(document: Document, page: Option<ChunkTextPage>) -> DocumentWithChunks {
    match page {
        Some(page) => DocumentWithChunks {
            document,
            chunks_truncated: Some((page.items.len() as u64) < page.total),
            chunks_total: Some(page.total),
            chunks: Some(page.items),
        },
        None => DocumentWithChunks {
            document,
            chunks: None,
            chunks_total: None,
            chunks_truncated: None,
        },
    }
}

/// Read a bounded text-only page of one document's chunks.
fn list_chunk_text_page(
    store: &Store,
    document_id: &str,
    limit: usize,
    max_content_bytes: usize,
) -> Result<ChunkTextPage, AppError> {
    chunk_text_page(
        store,
        document_id,
        None,
        limit.clamp(1, MAX_INCLUDED_CHUNKS),
        max_content_bytes,
        |content_bytes| {
            AppError::invalid(format!(
                "included chunk text needs {content_bytes} bytes, exceeding the \
                {max_content_bytes}-byte response budget; lower chunk_limit or set \
                include_chunks=false"
            ))
        },
    )
}

/// Chunks of `document_id` within `radius` (capped) of `chunk_index`.
pub fn expand_chunks(
    store: &Store,
    document_id: &str,
    chunk_index: i32,
    radius: u32,
) -> Result<Vec<ChunkText>, AppError> {
    let radius = radius.min(MAX_NEIGHBOR_RADIUS) as i32;
    let start = chunk_index.saturating_sub(radius);
    let end = chunk_index.saturating_add(radius);
    let limit = usize::try_from(radius)
        .unwrap_or(MAX_NEIGHBOR_RADIUS as usize)
        .saturating_mul(2)
        .saturating_add(1);
    let chunks = chunk_text_page(
        store,
        document_id.trim(),
        Some((start, end)),
        limit,
        MAX_INCLUDED_CHUNK_CONTENT_BYTES,
        |_| {
            AppError::invalid(format!(
                "expanded chunk text exceeds the {MAX_INCLUDED_CHUNK_CONTENT_BYTES}-byte response budget; lower radius"
            ))
        },
    )?
    .items;
    if chunks.is_empty() {
        return Err(AppError::not_found(format!(
            "no chunks around document_id={} chunk_index={chunk_index}",
            document_id.trim()
        )));
    }
    Ok(chunks)
}

/// `pack_context` use case shared by MCP and HTTP.
///
/// Owns the defaults (one neighbour chunk, `RAG_MAX_CONTEXT_TOKENS`) and the
/// blank-expansion rule so both transports pack identically.
#[derive(Debug, Clone, Default)]
pub struct PackContextCommand {
    pub hits: Vec<SearchHit>,
    pub max_tokens: Option<usize>,
    pub context_expansion: Option<String>,
    pub neighbor_chunks: Option<usize>,
}

/// Packed block plus the expanded hits it was cut from (trace provenance).
pub struct PackContextOutcome {
    pub expanded_hits: Vec<SearchHit>,
    pub packed: PackedContext,
}

/// Expand hits with neighbouring/parent context and pack them under budget.
/// Blocking: reads chunks from the store.
pub fn pack_context(
    store: &Store,
    config: &Config,
    command: PackContextCommand,
) -> Result<PackContextOutcome, AppError> {
    let expansion = non_blank(command.context_expansion)
        .as_deref()
        .map(ContextExpansion::parse)
        .transpose()?;
    let mut hits = command.hits;
    attach_context(
        store,
        &mut hits,
        expansion,
        command.neighbor_chunks.unwrap_or(1),
    )?;
    let packed = pack_hits(
        &hits,
        command.max_tokens.unwrap_or(config.max_context_tokens),
    );
    Ok(PackContextOutcome {
        expanded_hits: hits,
        packed,
    })
}

/// Documents nearest to the centroid of a seed document's chunk embeddings.
pub fn find_similar(
    store: &Store,
    config: &Config,
    query: SimilarDocumentsQuery,
) -> Result<Vec<SearchHit>, AppError> {
    let corpus_guard = acquire_corpus_search_guard(store, SearchMode::Vec)?;
    store
        .embedding_manifest()
        .require_embedding_manifest_match(config)?;
    let document_id = query.document_id.trim();
    let document = store
        .documents()
        .get_document(document_id)?
        .ok_or_else(|| AppError::not_found(format!("document not found: {document_id}")))?;
    let chunks = store.chunks().list_chunks_for_document(document_id)?;
    let dims = chunks
        .first()
        .map(|chunk| chunk.embedding.len())
        .unwrap_or(0);
    if dims == 0 {
        return Err(AppError::invalid(
            "seed document has no chunk embeddings; run doctor_repair first",
        ));
    }

    let mut centroid = vec![0.0f32; dims];
    for chunk in chunks.iter().filter(|chunk| chunk.embedding.len() == dims) {
        for (dst, value) in centroid.iter_mut().zip(&chunk.embedding) {
            *dst += *value;
        }
    }
    l2_normalize(&mut centroid);

    let top_k = query.top_k.clamp(1, MAX_TOP_K.saturating_sub(1));
    let mut hits = search_with_corpus_guard(
        store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: top_k + 1,
            query_text: Some(document.title),
            query_embedding: Some(centroid),
            wing: trimmed_non_blank(query.wing),
            room: trimmed_non_blank(query.room),
            diversity: Some(DiversityMode::CollapseByDocument),
            max_chunks_per_document: Some(1),
            fts_stemmer: query.fts_stemmer,
            ..SearchQuery::default()
        },
        &corpus_guard,
    )?;
    hits.retain(|hit| hit.document_id != document_id);
    hits.truncate(top_k);
    Ok(hits)
}

pub async fn execute_search_with_llm(
    store: &Store,
    embedder: &dyn EmbeddingProvider,
    config: &Config,
    command: SearchCommand,
    transform_llm: Option<&dyn crate::llm::ChatCompleter>,
) -> Result<Vec<SearchHit>, AppError> {
    execute_search_with_llm_and_reranker(store, embedder, config, command, transform_llm, None)
        .await
}

/// Like [`execute_search_with_llm`], with an optional override reranker (used by
/// offline eval `--settings-a/-b` profiles to exercise production fusion + rerank
/// with `MockReranker`).
pub async fn execute_search_with_llm_and_reranker(
    store: &Store,
    embedder: &dyn EmbeddingProvider,
    config: &Config,
    command: SearchCommand,
    transform_llm: Option<&dyn crate::llm::ChatCompleter>,
    reranker_override: Option<std::sync::Arc<dyn crate::rerank::RerankProvider>>,
) -> Result<Vec<SearchHit>, AppError> {
    let started = std::time::Instant::now();
    let budget = std::time::Duration::from_millis(command.timeout_ms.unwrap_or(5_000).max(1));
    let mode = resolve_search_mode(command.mode.as_deref(), command.default_mode)?;
    let command_rerank_requested = command.rerank.unwrap_or(false);
    let rewrite_requested = command.rewrite.unwrap_or(false);
    let hyde_requested = command.hyde.unwrap_or(false);
    // Query transforms first: the LLM call is potentially slow and must happen
    // before the corpus lane is acquired (same reasoning as the rerank stage
    // running after the store lock is released). Transform errors never fail
    // the request; they downgrade to plain search with a fallback reason.
    let transforms = run_query_transforms(
        config,
        transform_llm,
        &command.query,
        rewrite_requested,
        hyde_requested,
        mode,
        budget.saturating_sub(started.elapsed()),
    )
    .await;
    // Acquire before the potentially slow async embedding request. The read
    // guard both fast-fails an already-running source sync and prevents a new
    // sync from starting between the identity check, embedding, and exact
    // retrieval.
    let corpus_guard = acquire_corpus_search_guard(store, mode)?;
    if mode.needs_embedding() {
        crate::util::blocking_section(|| {
            store
                .embedding_manifest()
                .ensure_embedding_manifest(config)?;
            store
                .embedding_manifest()
                .require_embedding_manifest_match(config)
        })?;
    }
    let remaining = budget
        .checked_sub(started.elapsed())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| AppError::timeout("search timeout budget exceeded before embedding"))?;
    let mut query =
        tokio::time::timeout(remaining, prepare_search_with_mode(embedder, command, mode))
            .await
            .map_err(|_| AppError::timeout("search timeout budget exceeded during embedding"))??;
    // Rerank stage (opt-in): expand the returned candidate pool to
    // `rerank_top_n`, rerank after retrieval/finalization, then cut back to the
    // caller's `top_k`. Provider errors fall back to the un-reranked ranking.
    let reranker = match reranker_override {
        Some(provider) if command_rerank_requested => Some(provider),
        _ => maybe_build_reranker(config, command_rerank_requested),
    };
    let has_multi_leg = !transforms.variants.is_empty() || transforms.hyde_passage.is_some();
    let requested_top_k = query.top_k;
    let max_context_tokens = query.max_context_tokens;
    if reranker.is_some() {
        query.top_k = requested_top_k.max(config.rerank_top_n).min(MAX_TOP_K);
    }
    if reranker.is_some() || has_multi_leg {
        // Defer token-budget packing until after multi-leg fusion (and reranking,
        // if enabled) so earlier legs do not drop candidates before RRF.
        query.max_context_tokens = None;
    }
    let leg_remaining_ms = || -> Result<u64, AppError> {
        let rem = budget
            .checked_sub(started.elapsed())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| AppError::timeout("search timeout budget exceeded before retrieval"))?;
        Ok(rem.as_millis().max(1).min(u64::MAX as u128) as u64)
    };
    query.timeout_ms = Some(leg_remaining_ms()?);
    let query_text = query.query_text.clone();
    // Retrieval lists: original query, then one per rewrite variant, then the
    // HyDE leg (original query text + hypothetical-passage embedding).
    let mut lists = Vec::with_capacity(
        1 + transforms.variants.len() + transforms.hyde_passage.is_some() as usize,
    );
    lists.push(crate::util::blocking_section(|| {
        search_with_corpus_guard(store, &query, &corpus_guard)
    })?);
    // Every leg vector (rewrite variants when the mode embeds, then the HyDE
    // passage) in one embedder request instead of one round trip per leg.
    let mut leg_inputs: Vec<String> = Vec::new();
    if mode.needs_embedding() {
        leg_inputs.extend(transforms.variants.iter().cloned());
    }
    leg_inputs.extend(transforms.hyde_passage.iter().cloned());
    let mut leg_vectors = if leg_inputs.is_empty() {
        Vec::new()
    } else {
        let remaining = budget
            .checked_sub(started.elapsed())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| AppError::timeout("search timeout budget exceeded before embedding"))?;
        let vectors = tokio::time::timeout(remaining, embedder.embed(&leg_inputs))
            .await
            .map_err(|_| AppError::timeout("search timeout budget exceeded during embedding"))??;
        if vectors.len() != leg_inputs.len() {
            return Err(AppError::embeddings(format!(
                "embedder returned {} vectors for {} inputs",
                vectors.len(),
                leg_inputs.len()
            )));
        }
        vectors
    }
    .into_iter();
    for variant in &transforms.variants {
        let mut leg = query.clone();
        leg.query_text = Some(variant.clone());
        leg.embed_ms = None;
        leg.timeout_ms = Some(leg_remaining_ms()?);
        if mode.needs_embedding() {
            leg.query_embedding = Some(
                leg_vectors
                    .next()
                    .ok_or_else(|| AppError::embeddings("embedder returned no vector"))?,
            );
        }
        lists.push(crate::util::blocking_section(|| {
            search_with_corpus_guard(store, &leg, &corpus_guard)
        })?);
    }
    if transforms.hyde_passage.is_some() {
        let mut leg = query.clone();
        // HyDE is a pure dense hypothetical-passage leg; switching `Hybrid` -> `Vec`
        // prevents re-running BM25 on the original query text (and double-counting lexical).
        leg.mode = SearchMode::Vec;
        leg.query_embedding = Some(
            leg_vectors
                .next()
                .ok_or_else(|| AppError::embeddings("embedder returned no vector"))?,
        );
        leg.embed_ms = None;
        leg.timeout_ms = Some(leg_remaining_ms()?);
        lists.push(crate::util::blocking_section(|| {
            search_with_corpus_guard(store, &leg, &corpus_guard)
        })?);
    }
    // Release the corpus read guard before the external async reranker call so a
    // slow rerank provider cannot block exclusive corpus mutations.
    drop(corpus_guard);
    let mut hits = if lists.len() > 1 {
        // Each leg kept the per-document cap on its own; their union must too.
        let fused = crate::db::search::fuse_rrf_many(&lists, query.rrf_k, MAX_TOP_K);
        let mut fused = match crate::db::search::document_cap(&query) {
            Some(cap) => crate::db::search::collapse_by_document(fused, cap),
            None => fused,
        };
        fused.truncate(query.top_k);
        fused
    } else {
        lists.pop().unwrap_or_default()
    };
    transforms.stamp(&mut hits);
    // Retrieval is what the budget fails on. The reranker only gets what is
    // left of it and falls back to the retrieved order when that runs out.
    if started.elapsed() > budget {
        return Err(AppError::timeout(
            "search timeout budget exceeded after retrieval",
        ));
    }
    if let Some(reranker) = reranker {
        hits = rerank_hits_or_fallback(
            reranker,
            query_text.as_deref().unwrap_or_default(),
            hits,
            requested_top_k,
            max_context_tokens,
            budget.saturating_sub(started.elapsed()),
        )
        .await;
    } else if has_multi_leg && let Some(budget) = max_context_tokens {
        hits = crate::search_pack::pack_hits(&hits, budget).hits;
    }
    for hit in &mut hits {
        if let Some(explanation) = &mut hit.explanation {
            explanation.total_ms = started.elapsed().as_secs_f64() * 1_000.0;
        }
    }
    Ok(hits)
}

#[derive(Debug, Default)]
struct TransformOutcome {
    variants: Vec<String>,
    hyde_passage: Option<String>,
    rewrite_ms: Option<f64>,
    hyde_ms: Option<f64>,
    /// Fallback markers, e.g. `query_rewrite_fallback`.
    fallbacks: Vec<&'static str>,
}

impl TransformOutcome {
    fn stamp(self, hits: &mut [SearchHit]) {
        if self.variants.is_empty() && self.hyde_passage.is_none() && self.fallbacks.is_empty() {
            return;
        }
        for hit in hits {
            let explanation = hit
                .explanation
                .get_or_insert_with(crate::models::SearchExplanation::default);
            if !self.variants.is_empty() {
                explanation.reasons.push("query_rewrite".into());
                explanation.rewrite_ms = self.rewrite_ms;
            }
            if self.hyde_passage.is_some() {
                explanation.reasons.push("hyde".into());
                explanation.hyde_ms = self.hyde_ms;
            }
            for fallback in &self.fallbacks {
                explanation.reasons.push((*fallback).into());
            }
        }
    }
}

async fn run_query_transforms(
    config: &Config,
    llm_override: Option<&dyn crate::llm::ChatCompleter>,
    query: &str,
    rewrite_requested: bool,
    hyde_requested: bool,
    mode: SearchMode,
    budget: std::time::Duration,
) -> TransformOutcome {
    use crate::query_transform as qt;
    let mut outcome = TransformOutcome::default();
    if !rewrite_requested && !hyde_requested {
        return outcome;
    }
    if budget.is_zero() {
        tracing::warn!("query transform skipped: search timeout budget already exhausted");
        if rewrite_requested {
            outcome.fallbacks.push("query_rewrite_fallback");
        }
        if hyde_requested {
            outcome.fallbacks.push("hyde_fallback");
        }
        return outcome;
    }
    // HyDE only contributes a dense leg; in lex mode it is a no-op fallback.
    let hyde_requested = if hyde_requested && !mode.needs_embedding() {
        tracing::warn!("hyde=true ignored in lex mode; plain search");
        outcome.fallbacks.push("hyde_fallback");
        false
    } else {
        hyde_requested
    };

    // Build clients up front (owned) so borrowed trait objects stay valid.
    let build = |kind: qt::TransformKind| -> Option<crate::llm::ChatClient> {
        match qt::build_transform_llm(config, kind) {
            Ok(Some(client)) => Some(client),
            Ok(None) => {
                tracing::warn!(
                    kind = kind.as_str(),
                    "transform requested but RAG_LLM_ENABLED=false; plain search"
                );
                None
            }
            Err(error) => {
                tracing::warn!(kind = kind.as_str(), error = %error, "transform LLM build failed; plain search");
                None
            }
        }
    };
    let rewrite_client = if llm_override.is_none() && rewrite_requested {
        build(qt::TransformKind::Rewrite)
    } else {
        None
    };
    let hyde_client = if llm_override.is_none() && hyde_requested {
        build(qt::TransformKind::Hyde)
    } else {
        None
    };

    let transform_started = std::time::Instant::now();
    if rewrite_requested {
        let llm: Option<&dyn crate::llm::ChatCompleter> = llm_override.or_else(|| {
            rewrite_client
                .as_ref()
                .map(|c| c as &dyn crate::llm::ChatCompleter)
        });
        match llm {
            Some(llm) => {
                let started = std::time::Instant::now();
                match tokio::time::timeout(budget, qt::rewrite_queries(llm, config, query)).await {
                    Ok(Ok(variants)) => {
                        outcome.rewrite_ms = Some(started.elapsed().as_secs_f64() * 1_000.0);
                        outcome.variants = variants;
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(error = %error, "query rewrite failed; plain search");
                        outcome.fallbacks.push("query_rewrite_fallback");
                    }
                    Err(_) => {
                        tracing::warn!("query rewrite exceeded search budget; plain search");
                        outcome.fallbacks.push("query_rewrite_fallback");
                    }
                }
            }
            None => outcome.fallbacks.push("query_rewrite_fallback"),
        }
    }
    if hyde_requested {
        let hyde_budget = budget.saturating_sub(transform_started.elapsed());
        if hyde_budget.is_zero() {
            tracing::warn!("hyde skipped; query transform budget exhausted");
            outcome.fallbacks.push("hyde_fallback");
        } else {
            let llm: Option<&dyn crate::llm::ChatCompleter> = llm_override.or_else(|| {
                hyde_client
                    .as_ref()
                    .map(|c| c as &dyn crate::llm::ChatCompleter)
            });
            match llm {
                Some(llm) => {
                    let started = std::time::Instant::now();
                    match tokio::time::timeout(hyde_budget, qt::hyde_passage(llm, config, query))
                        .await
                    {
                        Ok(Ok(passage)) => {
                            outcome.hyde_ms = Some(started.elapsed().as_secs_f64() * 1_000.0);
                            outcome.hyde_passage = Some(passage);
                        }
                        Ok(Err(error)) => {
                            tracing::warn!(error = %error, "hyde generation failed; plain search");
                            outcome.fallbacks.push("hyde_fallback");
                        }
                        Err(_) => {
                            tracing::warn!("hyde generation exceeded search budget; plain search");
                            outcome.fallbacks.push("hyde_fallback");
                        }
                    }
                }
                None => outcome.fallbacks.push("hyde_fallback"),
            }
        }
    }
    outcome
}

pub(crate) fn maybe_build_reranker(
    config: &Config,
    requested: bool,
) -> Option<std::sync::Arc<dyn crate::rerank::RerankProvider>> {
    match requested {
        true => match crate::rerank::build_provider(config) {
            Ok(provider) => provider,
            Err(error) => {
                tracing::warn!(error = %error, "rerank provider build failed; continuing without rerank");
                None
            }
        },
        false => None,
    }
}

pub(crate) async fn rerank_hits_or_fallback(
    reranker: std::sync::Arc<dyn crate::rerank::RerankProvider>,
    query_text: &str,
    mut hits: Vec<SearchHit>,
    requested_top_k: usize,
    max_context_tokens: Option<usize>,
    remaining: std::time::Duration,
) -> Vec<SearchHit> {
    let rerank_started = std::time::Instant::now();
    let documents: Vec<String> = hits
        .iter()
        .map(|hit| crate::rerank::truncate_candidate(&hit.content))
        .collect();
    let rerank_ms = || rerank_started.elapsed().as_secs_f64() * 1_000.0;
    let reranked = tokio::time::timeout(remaining, reranker.rerank(query_text, &documents))
        .await
        .unwrap_or_else(|_| Err(AppError::timeout("rerank exceeded the search time budget")));
    match reranked {
        Ok(scores) => match crate::rerank::apply_rerank_scores(&mut hits, &scores) {
            Ok(()) => {
                let ms = rerank_ms();
                for hit in &mut hits {
                    if let Some(explanation) = &mut hit.explanation {
                        explanation.rerank_ms = Some(ms);
                    }
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, "rerank scoring failed; keeping original ranking");
                mark_rerank_fallback(&mut hits);
            }
        },
        Err(error) => {
            tracing::warn!(error = %error, "rerank provider failed; keeping original ranking");
            mark_rerank_fallback(&mut hits);
        }
    }
    hits.truncate(requested_top_k);
    // The pool was fetched with an expanded top_k, so re-apply the citation
    // token budget against the reranked prefix.
    if let Some(budget) = max_context_tokens {
        hits = crate::search_pack::pack_hits(&hits, budget).hits;
    }
    hits
}

fn mark_rerank_fallback(hits: &mut [SearchHit]) {
    for hit in hits {
        hit.explanation
            .get_or_insert_with(crate::models::SearchExplanation::default)
            .reasons
            .push("rerank_fallback".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_request_drops_blank_scope_and_applies_config_defaults() {
        let config = Config::for_tests();
        let command = SearchRequest {
            query: "q".into(),
            mode: Some("  ".into()),
            wing: Some("".into()),
            room: Some("src".into()),
            diversity: Some(" ".into()),
            ..SearchRequest::default()
        }
        .into_command(&config);
        assert_eq!(command.mode, None);
        assert_eq!(command.wing, None);
        assert_eq!(command.room.as_deref(), Some("src"));
        assert_eq!(command.diversity, None);
        assert_eq!(command.timeout_ms, Some(DEFAULT_SEARCH_TIMEOUT_MS));
        assert_eq!(command.max_context_tokens, Some(config.max_context_tokens));
        assert_eq!(
            command.max_chunks_per_document,
            Some(config.max_chunks_per_doc)
        );
    }
    use crate::embeddings::MockEmbedder;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingEmbedder {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl EmbeddingProvider for CountingEmbedder {
        async fn embed(&self, texts: &[String]) -> crate::error::Result<Vec<Vec<f32>>> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(vec![vec![1.0, 0.0]; texts.len()])
        }

        fn dimensions(&self) -> usize {
            2
        }
    }

    fn command(query: &str) -> SearchCommand {
        SearchCommand {
            query: query.into(),
            mode: Some("lex".into()),
            default_mode: SearchMode::Hybrid,
            top_k: None,
            default_top_k: 7,
            document_id: Some(" ".into()),
            wing: Some(" rag ".into()),
            room: None,
            layer: None,
            source_file: None,
            include_archived: false,
            min_score: None,
            diversity: None,
            group_by: Some("document".into()),
            recency_half_life_days: None,
            max_context_tokens: Some(500),
            max_chunks_per_document: Some(2),
            context_expansion: Some("neighbors".into()),
            neighbor_chunks: Some(3),
            timeout_ms: None,
            fts_stemmer: "porter".into(),
            rrf_k: None,
            rerank: None,
            rewrite: None,
            hyde: None,
        }
    }

    struct StalledProvider;

    #[async_trait::async_trait]
    impl crate::rerank::RerankProvider for StalledProvider {
        async fn rerank(
            &self,
            _query: &str,
            _documents: &[String],
        ) -> crate::error::Result<Vec<f32>> {
            std::future::pending().await
        }
    }

    #[async_trait::async_trait]
    impl EmbeddingProvider for StalledProvider {
        async fn embed(&self, _texts: &[String]) -> crate::error::Result<Vec<Vec<f32>>> {
            std::future::pending().await
        }

        fn dimensions(&self) -> usize {
            8
        }
    }

    #[tokio::test]
    async fn stalled_reranker_falls_back_to_the_retrieved_order() {
        let hits: Vec<SearchHit> = ["first", "second", "third"]
            .into_iter()
            .map(|id| SearchHit {
                chunk_id: id.into(),
                content: id.into(),
                ..SearchHit::default()
            })
            .collect();
        let reranked = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            rerank_hits_or_fallback(
                std::sync::Arc::new(StalledProvider),
                "query",
                hits,
                2,
                None,
                std::time::Duration::from_millis(20),
            ),
        )
        .await
        .expect("a stalled reranker must not stall the search");
        let ids: Vec<&str> = reranked.iter().map(|hit| hit.chunk_id.as_str()).collect();
        assert_eq!(ids, ["first", "second"]);
        assert!(reranked.iter().all(|hit| {
            hit.explanation.as_ref().is_some_and(|explanation| {
                explanation.reasons.iter().any(|r| r == "rerank_fallback")
            })
        }));
    }

    #[tokio::test]
    async fn multi_query_embedding_is_bounded_by_the_search_timeout() {
        let store = crate::testkit::temp_store();
        let config = Config {
            embedding_dims: 8,
            ..Config::for_tests()
        };
        let command = MultiQuerySearchCommand {
            queries: vec!["one".into(), "two".into()],
            mode: Some("vec".into()),
            timeout_ms: Some(20),
            ..MultiQuerySearchCommand::default()
        };
        let outcome = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            multi_query_search(&store, &StalledProvider, &config, command),
        )
        .await
        .expect("a stalled embedder must not hold the corpus guard");
        assert!(matches!(outcome, Err(AppError::Timeout(_))), "{outcome:?}");
        // The guard is released: a writer can take the corpus lane again.
        assert!(
            store
                .corpus_lane()
                .try_embedding_write_guard(&config, "test")
                .is_ok()
        );
    }

    #[tokio::test]
    async fn search_command_preserves_adapter_defaults_and_normalizes_filters() {
        let query = prepare_search(&MockEmbedder::new(8), command("  architecture  "))
            .await
            .unwrap();
        assert_eq!(query.mode, SearchMode::Lex);
        assert_eq!(query.top_k, 7);
        assert_eq!(query.query_text.as_deref(), Some("architecture"));
        assert_eq!(query.wing.as_deref(), Some("rag"));
        assert!(query.document_id.is_none());
        assert_eq!(query.diversity, Some(DiversityMode::CollapseByDocument));
        assert_eq!(query.context_expansion, Some(ContextExpansion::Neighbors));
        assert!(query.query_embedding.is_none());
    }

    #[tokio::test]
    async fn search_command_validates_before_embedding() {
        let embedder = MockEmbedder::new(8);
        assert!(prepare_search(&embedder, command("   ")).await.is_err());
        let mut invalid = command("valid");
        invalid.recency_half_life_days = Some(0.0);
        assert!(prepare_search(&embedder, invalid).await.is_err());
        let mut invalid = command("valid");
        invalid.group_by = Some("chunk".into());
        assert!(prepare_search(&embedder, invalid).await.is_err());
        let mut invalid = command("valid");
        invalid.rrf_k = Some(0.0);
        assert!(prepare_search(&embedder, invalid).await.is_err());
        let mut invalid = command("valid");
        invalid.rrf_k = Some(f32::NAN);
        assert!(prepare_search(&embedder, invalid).await.is_err());
    }

    #[tokio::test]
    async fn active_source_sync_rejects_hybrid_before_embedding_provider_call() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = crate::testkit::open_test_store(&dir.path().join("pre-embed-busy.duckdb"))
            .expect("open");
        let sync_guard = store
            .corpus_lane()
            .corpus_mutation_lane()
            .write_owned()
            .await;
        let embedder = CountingEmbedder {
            calls: AtomicUsize::new(0),
        };
        let config = Config {
            db_path: store.path().to_path_buf(),
            ..Config::for_tests()
        };
        let mut request = command("needle");
        request.mode = Some("hybrid".into());

        let error = execute_search(&store, &embedder, &config, request)
            .await
            .unwrap_err();
        assert!(matches!(error, AppError::Busy(_)));
        assert_eq!(embedder.calls.load(Ordering::Relaxed), 0);
        drop(sync_guard);
    }

    #[tokio::test]
    async fn multi_query_search_embeds_all_rewrites_in_one_provider_call() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store =
            crate::testkit::open_test_store(&dir.path().join("multi-query.duckdb")).expect("open");
        let embedder = CountingEmbedder {
            calls: AtomicUsize::new(0),
        };
        let config = Config {
            db_path: store.path().to_path_buf(),
            embedding_dims: 2,
            ..Config::for_tests()
        };
        let hits = multi_query_search(
            &store,
            &embedder,
            &config,
            MultiQuerySearchCommand {
                queries: vec!["alpha".into(), "beta".into(), "gamma".into()],
                mode: Some("vec".into()),
                ..MultiQuerySearchCommand::default()
            },
        )
        .await
        .expect("empty corpus still answers");
        assert!(hits.is_empty());
        assert_eq!(embedder.calls.load(Ordering::Relaxed), 1);

        let too_many = MultiQuerySearchCommand {
            queries: vec!["q".into(); MAX_MULTI_QUERIES + 1],
            ..MultiQuerySearchCommand::default()
        };
        assert!(
            multi_query_search(&store, &embedder, &config, too_many)
                .await
                .is_err()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn search_timeout_cancels_embedding_and_releases_the_corpus_lane() {
        struct MarkDropped<'a>(&'a AtomicUsize);
        impl Drop for MarkDropped<'_> {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        struct NeverReturns {
            entered: AtomicUsize,
            dropped: AtomicUsize,
        }
        #[async_trait]
        impl EmbeddingProvider for NeverReturns {
            async fn embed(&self, _: &[String]) -> crate::error::Result<Vec<Vec<f32>>> {
                self.entered.fetch_add(1, Ordering::SeqCst);
                let _drop = MarkDropped(&self.dropped);
                std::future::pending().await
            }
            fn dimensions(&self) -> usize {
                8
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let store = crate::testkit::open_test_store(&dir.path().join("deadline.duckdb")).unwrap();
        let config = Config {
            embedding_dims: 8,
            ..Config::for_tests()
        };
        // Cold DuckDB identity queries must not spend a 20ms wall-clock budget
        // before the provider is reached on a loaded runner. Paused async time
        // expires the provider deterministically without waiting five real seconds.
        store
            .embedding_manifest()
            .ensure_embedding_manifest(&config)
            .unwrap();
        let provider = NeverReturns {
            entered: AtomicUsize::new(0),
            dropped: AtomicUsize::new(0),
        };
        let mut request = command("needle");
        request.mode = Some("vec".into());
        request.timeout_ms = Some(5_000);
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            execute_search(&store, &provider, &config, request),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("timeout budget exceeded during embedding")
        );
        assert_eq!(provider.entered.load(Ordering::SeqCst), 1);
        assert_eq!(provider.dropped.load(Ordering::SeqCst), 1);
        assert!(
            store
                .corpus_lane()
                .corpus_mutation_lane()
                .try_write_owned()
                .is_ok()
        );
    }

    struct FixedTransformLlm(&'static str);

    #[async_trait::async_trait]
    impl crate::llm::ChatCompleter for FixedTransformLlm {
        fn model(&self) -> &str {
            "mock-transform"
        }

        async fn complete(&self, _: &[crate::llm::ChatMessage]) -> Result<String, AppError> {
            Ok(self.0.to_string())
        }

        async fn complete_with_max_tokens(
            &self,
            _: &[crate::llm::ChatMessage],
            _: u32,
        ) -> Result<String, AppError> {
            Ok(self.0.to_string())
        }
    }

    struct BasisEmbedder;

    #[async_trait::async_trait]
    impl EmbeddingProvider for BasisEmbedder {
        async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, AppError> {
            Ok(texts
                .iter()
                .map(|t| {
                    if t.contains("hyde-passage") || t.contains("semantic_doc") {
                        vec![0.0, 1.0, 0.0, 0.0]
                    } else if t.contains("alpha") {
                        vec![0.0, 0.0, 1.0, 0.0]
                    } else {
                        vec![1.0, 0.0, 0.0, 0.0]
                    }
                })
                .collect())
        }

        fn dimensions(&self) -> usize {
            4
        }
    }

    #[tokio::test]
    async fn multi_leg_rewrite_without_reranker_enforces_context_budget() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::testkit::open_test_store(&dir.path().join("pack.lin")).unwrap();
        let cfg = Config {
            embedding_dims: 4,
            llm_enabled: true,
            query_rewrite_cache_size: 0,
            ..Config::for_tests()
        };
        let embedder = MockEmbedder::new(4);
        let emb_arc: std::sync::Arc<dyn EmbeddingProvider> =
            std::sync::Arc::new(MockEmbedder::new(4));
        let svc = crate::ingest::IngestService::new(&store, &emb_arc, &cfg);
        for (i, word) in ["alpha", "beta", "gamma"].iter().enumerate() {
            let body = format!("{word} {}", "context word ".repeat(18));
            svc.ingest(crate::ingest::IngestCommand {
                text: body,
                title: Some(format!("Doc {i}")),
                uri: Some(format!("text://doc-{i}")),
                metadata_json: None,
                wing: None,
                room: None,
                source_file: None,
                layer: "raw".into(),
                kind: "document".into(),
                immutable: false,
            })
            .await
            .unwrap();
        }
        let llm = FixedTransformLlm(r#"["beta", "gamma"]"#);
        store.maintenance().ensure_fts(&cfg.fts_stemmer).unwrap();
        let mut req = command("alpha");
        req.wing = None;
        req.mode = Some("lex".into());
        req.rewrite = Some(true);
        req.rerank = Some(false);
        req.max_context_tokens = Some(25);
        let hits = execute_search_with_llm(&store, &embedder, &cfg, req, Some(&llm))
            .await
            .unwrap();
        assert!(!hits.is_empty());
        let packed = crate::search_pack::pack_hits(&hits, 25);
        assert_eq!(hits.len(), packed.hits.len());
    }

    #[tokio::test]
    async fn hyde_in_hybrid_mode_runs_vec_leg_without_double_bm25() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::testkit::open_test_store(&dir.path().join("hyde-vec.lin")).unwrap();
        let cfg = Config {
            embedding_dims: 4,
            llm_enabled: true,
            hyde_cache_size: 0,
            ..Config::for_tests()
        };
        let emb = BasisEmbedder;
        let emb_arc: std::sync::Arc<dyn EmbeddingProvider> = std::sync::Arc::new(BasisEmbedder);
        let svc = crate::ingest::IngestService::new(&store, &emb_arc, &cfg);
        // Lex-only doc matches original BM25 query `"needle"` but has orthogonal vector.
        svc.ingest(crate::ingest::IngestCommand {
            text: "needle only keyword alpha match".into(),
            title: Some("LexOnly".into()),
            uri: Some("text://lex-only".into()),
            metadata_json: None,
            wing: None,
            room: None,
            source_file: None,
            layer: "raw".into(),
            kind: "document".into(),
            immutable: false,
        })
        .await
        .unwrap();
        // Semantic doc lacks `"needle"` and matches only the HyDE passage vector.
        svc.ingest(crate::ingest::IngestCommand {
            text: "semantic_doc unrelated vocabulary".into(),
            title: Some("Semantic".into()),
            uri: Some("text://semantic".into()),
            metadata_json: None,
            wing: None,
            room: None,
            source_file: None,
            layer: "raw".into(),
            kind: "document".into(),
            immutable: false,
        })
        .await
        .unwrap();
        let llm = FixedTransformLlm("hyde-passage description");
        store.maintenance().ensure_fts(&cfg.fts_stemmer).unwrap();
        let mut req = command("needle");
        req.wing = None;
        req.mode = Some("hybrid".into());
        req.hyde = Some(true);
        req.rerank = Some(false);
        let hits = execute_search_with_llm(&store, &emb, &cfg, req, Some(&llm))
            .await
            .unwrap();
        assert_eq!(hits.len(), 2);
        // Leg 0 (`needle`, vec `[1,0,0,0]`): both docs have vec cos 0, LexOnly is #1 (BM25 > 0).
        // Leg 1 (`hyde-passage`, vec `[0,1,0,0]`): in Vec mode Semantic gets cos 1.0 (#1),
        // tying with LexOnly in symmetric RRF instead of losing to double-counted BM25.
        assert!(
            (hits[0].score - hits[1].score).abs() < 1e-6,
            "hits={hits:#?}"
        );
    }
}
