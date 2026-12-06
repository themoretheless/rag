//! Vector, lexical, and hybrid (RRF) search over stored chunks.
//!
//! - **vec**: cosine similarity over embeddings (Rust-side full scan).
//! - **lex**: Okapi BM25 over the `lin` store (`db::fts`); otherwise simple
//!   term-frequency ranking in Rust (same public API).
//! - **hybrid**: reciprocal rank fusion of lex + vec lists.
//!
//! Post-processing: `min_score` filter, document diversity collapse
//! (`max_chunks_per_document`), and citation snippets on each hit.

use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tracing::{debug, warn};

use crate::error::{AppError, Result};
use crate::models::{SearchContextChunk, SearchExplanation, SearchHit, SearchMode};

#[cfg(test)]
use crate::util::vector::cosine_similarity;

use super::fts::{self, LexFilters};
use super::lin_engine::{
    LinReader, cell_arc_vec, cell_bool, cell_f64, cell_i64, cell_i64_opt, cell_nonempty_string,
    cell_str, cell_string, cell_ts,
};
use super::store::{ChunkBody, Store, embedding_digest_vec};

/// Default RRF rank constant (Cormack / common IR practice).
pub const DEFAULT_RRF_K: f32 = 60.0;

/// Default max snippet length in Unicode characters.
pub const DEFAULT_SNIPPET_CHARS: usize = 200;

/// Extra candidates pulled from each list before fusion / collapse.
const CANDIDATE_MULTIPLIER: usize = 5;
const CANDIDATE_FLOOR: usize = 50;
/// Hard per-source bound for adaptive diversity refill.
const MAX_DIVERSITY_CANDIDATES: usize = 4096;
pub const MAX_TOP_K: usize = 100;
pub const MAX_QUERY_CHARS: usize = 4096;

/// Result diversity strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiversityMode {
    /// Maximal Marginal Relevance (relevance vs. token-set overlap with selected).
    Mmr,
    /// Keep at most N chunks per document (highest rank first).
    CollapseByDocument,
}

/// Optional source-aware expansion applied after ranking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextExpansion {
    Neighbors,
    ParentSection,
    /// Stored parent/child hierarchy: a hit on a leaf chunk returns its parent
    /// chunk plus sibling leaves (the full section / code item), deduped when
    /// several hits share one parent. Chunks with no stored parent keep their
    /// own body.
    Parent,
}

impl ContextExpansion {
    /// Parse a context expansion name (`neighbors` or `parent_section`, with aliases).
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "neighbors" | "neighboring_chunks" => Ok(Self::Neighbors),
            "parent_section" | "section" => Ok(Self::ParentSection),
            "parent" | "parent_chunk" | "parent_chunks" => Ok(Self::Parent),
            other => Err(AppError::config(format!(
                "invalid context_expansion '{other}': expected 'neighbors', 'parent_section', or 'parent'"
            ))),
        }
    }
}

impl DiversityMode {
    /// Parse tool wire name: `mmr` | `collapse_by_document`.
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mmr" => Ok(Self::Mmr),
            "collapse_by_document" | "collapse" => Ok(Self::CollapseByDocument),
            other => Err(AppError::config(format!(
                "invalid diversity '{other}': expected 'mmr' or 'collapse_by_document'"
            ))),
        }
    }
}

/// Parameters for multi-mode search.
#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub mode: SearchMode,
    pub top_k: usize,
    /// Optional free-text query (required for `lex` / `hybrid`; used for snippets).
    pub query_text: Option<String>,
    /// Dense query embedding (required for `vec` / `hybrid`).
    pub query_embedding: Option<Vec<f32>>,
    pub document_id: Option<String>,
    /// Filter documents by wing (MemPalace-style scope).
    pub wing: Option<String>,
    /// Filter documents by room.
    pub room: Option<String>,
    /// Filter documents by layer (`raw`, `wiki`, …).
    pub layer: Option<String>,
    /// Filter documents by provenance `source_file`.
    pub source_file: Option<String>,
    /// When false (default), exclude documents with status `archived` / `tombstone`.
    pub include_archived: bool,
    /// Drop hits whose primary `score` is strictly below this threshold.
    pub min_score: Option<f32>,
    /// Diversity strategy (`mmr` or `collapse_by_document`).
    pub diversity: Option<DiversityMode>,
    /// Cap retained hits per `document_id`. `None` = no cap (unless diversity needs a default).
    pub max_chunks_per_document: Option<usize>,
    /// Optional freshness boost half-life. `None` keeps ranking unchanged.
    pub recency_half_life_days: Option<f64>,
    /// Complete citation-block budget (~4 chars/token), including expanded text and headers.
    pub max_context_tokens: Option<usize>,
    /// Opt-in source context expansion; absent preserves the ranked chunk body.
    pub context_expansion: Option<ContextExpansion>,
    /// Chunks on each side for `neighbors` (default 1).
    pub neighbor_chunks: usize,
    /// RRF constant `k` in `1 / (k + rank)`. Default [`DEFAULT_RRF_K`].
    pub rrf_k: f32,
    /// Max characters for [`SearchHit::snippet`]. `0` disables snippets.
    pub snippet_max_chars: usize,
    /// FTS stemmer (`porter`, language name, or `none`). Default `porter`.
    pub fts_stemmer: String,
    /// Injectable clock for deterministic freshness tests.
    pub now: Option<chrono::DateTime<chrono::Utc>>,
    /// Synchronous search budget checked between retrieval stages.
    pub timeout_ms: Option<u64>,
    /// Query embedding time measured by the caller (reported in `explanation.embed_ms`).
    pub embed_ms: Option<f64>,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            mode: SearchMode::Vec,
            top_k: 5,
            query_text: None,
            query_embedding: None,
            document_id: None,
            wing: None,
            room: None,
            layer: None,
            source_file: None,
            include_archived: false,
            min_score: None,
            diversity: None,
            max_chunks_per_document: None,
            recency_half_life_days: None,
            max_context_tokens: None,
            context_expansion: None,
            neighbor_chunks: 1,
            rrf_k: DEFAULT_RRF_K,
            snippet_max_chars: DEFAULT_SNIPPET_CHARS,
            fts_stemmer: "porter".into(),
            now: None,
            timeout_ms: Some(5_000),
            embed_ms: None,
        }
    }
}

/// Per-stage wall-clock timings collected while running one search mode.
#[derive(Debug, Clone, Copy, Default)]
struct StageTimings {
    vec_ms: Option<f64>,
    lex_ms: Option<f64>,
}

/// Stamp 1-based candidate ranks (`rank_vec` / `rank_lex`) before fusion.
fn stamp_ranks(hits: &mut [SearchHit], lexical: bool) {
    for (index, hit) in hits.iter_mut().enumerate() {
        let rank = Some((index + 1) as u32);
        if lexical {
            hit.rank_lex = rank;
        } else {
            hit.rank_vec = rank;
        }
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1_000.0
}

/// Rank chunks by cosine similarity to `query_embedding` and return the top hits.
///
/// Backward-compatible vector-only entry point used by MCP tools and integration
/// tests. Prefer [`search`] for lex/hybrid, min_score, and diversity.
pub fn search_chunks(
    store: &Store,
    query_embedding: &[f32],
    top_k: usize,
    document_id: Option<&str>,
) -> Result<Vec<SearchHit>> {
    search(
        store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k,
            query_embedding: Some(query_embedding.to_vec()),
            document_id: document_id.map(str::to_string),
            ..SearchQuery::default()
        },
    )
}

/// Multi-mode search: `vec` | `lex` | `hybrid` with optional filters, min_score,
/// diversity, token pack, and citation fields (`score_*`, `snippet`, offsets).
pub fn search(store: &Store, query: &SearchQuery) -> Result<Vec<SearchHit>> {
    if query.top_k == 0 {
        return Ok(Vec::new());
    }

    let corpus_guard = acquire_corpus_search_guard(store, query.mode)?;
    search_with_corpus_guard(store, query, &corpus_guard)
}

/// Acquire the corpus coordination guard required by every retrieval mode.
///
/// The returned read guard permits concurrent searches and prevents an
/// exclusive corpus mutation from starting until the caller finishes. An
/// active mutation produces a retryable [`AppError::Busy`] before embedding,
/// FTS, or vector work.
pub struct CorpusSearchGuard {
    _guard: tokio::sync::OwnedRwLockReadGuard<()>,
}

pub fn acquire_corpus_search_guard(store: &Store, _mode: SearchMode) -> Result<CorpusSearchGuard> {
    let guard = store.try_corpus_idle_guard().ok_or_else(|| {
        AppError::busy("exclusive corpus mutation is active; retry search after it completes")
    })?;
    Ok(CorpusSearchGuard { _guard: guard })
}

/// Run search while the caller keeps its corpus read guard alive.
///
/// Transport orchestration uses this after acquiring the guard before an async
/// embedding request. Direct synchronous callers should use [`search`].
pub fn search_with_corpus_guard(
    store: &Store,
    query: &SearchQuery,
    _corpus_guard: &CorpusSearchGuard,
) -> Result<Vec<SearchHit>> {
    validate_query(query)?;
    // Source sync advances the global chunk generation once per committed
    // document. Starting exact lexical retrieval in the middle of that stream
    // would rebuild BM25 (and hybrid's vector input) only to invalidate it on
    // the next commit. The guard fast-fails before this function and preserves
    // normal read-your-writes once the writer releases.
    let started = Instant::now();
    let mut pool = candidate_pool_size(query.top_k);
    let filters = scope_filters(query);

    // Exhaustive dispatch only: new SearchMode variants must add a run_* arm here
    // (and update SearchMode::as_str / parse / needs_*). Do not use `_`.
    let mut timings = StageTimings::default();
    let mut refill_rounds = 0;
    let mut reached_refill_cap = false;
    let hits = loop {
        enforce_timeout(started, query.timeout_ms, "candidate refill")?;
        let round_started = Instant::now();
        let mut round_timings = StageTimings::default();
        let hits = match query.mode {
            SearchMode::Vec => {
                let mut hits = run_vec(store, query, pool, &filters)?;
                round_timings.vec_ms = Some(elapsed_ms(round_started));
                stamp_ranks(&mut hits, false);
                hits
            }
            SearchMode::Lex => {
                let mut hits = run_lex(store, query, pool, &filters)?;
                round_timings.lex_ms = Some(elapsed_ms(round_started));
                stamp_ranks(&mut hits, true);
                hits
            }
            SearchMode::Hybrid => {
                match run_hybrid(store, query, pool, &filters, &mut round_timings)? {
                    HybridOutcome::Fused(h) => h,
                    HybridOutcome::VecOnly(h) => h,
                }
            }
        };
        if let Some(ms) = round_timings.vec_ms {
            *timings.vec_ms.get_or_insert(0.0) += ms;
        }
        if let Some(ms) = round_timings.lex_ms {
            *timings.lex_ms.get_or_insert(0.0) += ms;
        }
        enforce_timeout(started, query.timeout_ms, "candidate retrieval")?;
        // The hybrid union is at least as large as either component list; a
        // union smaller than `pool` therefore means both sources are exhausted.
        let short = diversity_capacity(&hits, query).is_some_and(|count| count < query.top_k);
        if !short || hits.len() < pool || query.document_id.is_some() {
            break hits;
        }
        if pool >= MAX_DIVERSITY_CANDIDATES {
            reached_refill_cap = true;
            break hits;
        }
        pool = (pool * 2).min(MAX_DIVERSITY_CANDIDATES);
        refill_rounds += 1;
    };

    enforce_timeout(started, query.timeout_ms, "retrieval")?;
    let retrieval_ms = elapsed_ms(started);
    let post_started = Instant::now();
    let mut hits = finalize_hits(store, hits, query)?;
    enforce_timeout(started, query.timeout_ms, "post-processing")?;
    let postprocess_ms = elapsed_ms(post_started);
    let total_ms = elapsed_ms(started);
    let rrf_k = matches!(query.mode, SearchMode::Hybrid).then_some(query.rrf_k);
    for hit in &mut hits {
        let explanation = hit
            .explanation
            .get_or_insert_with(SearchExplanation::default);
        if refill_rounds > 0 {
            explanation
                .reasons
                .push("diversity_candidate_refill".into());
        }
        if reached_refill_cap {
            explanation
                .reasons
                .push("diversity_candidate_cap_reached".into());
        }
        explanation.retrieval_ms = retrieval_ms;
        explanation.postprocess_ms = postprocess_ms;
        explanation.total_ms = total_ms;
        explanation.embed_ms = query.embed_ms;
        explanation.vec_ms = timings.vec_ms;
        explanation.lex_ms = timings.lex_ms;
        explanation.rrf_k = rrf_k;
    }
    Ok(hits)
}

fn validate_query(query: &SearchQuery) -> Result<()> {
    if query.top_k > MAX_TOP_K {
        return Err(AppError::config(format!(
            "top_k {} exceeds hard cap {MAX_TOP_K}",
            query.top_k
        )));
    }
    if let Some(text) = query.query_text.as_deref() {
        if text.trim().is_empty() {
            return Err(AppError::config("search query must not be empty"));
        }
        let chars = text.chars().count();
        if chars > MAX_QUERY_CHARS {
            return Err(AppError::config(format!(
                "search query has {chars} characters; maximum is {MAX_QUERY_CHARS}"
            )));
        }
    }
    Ok(())
}

fn enforce_timeout(started: Instant, timeout_ms: Option<u64>, stage: &str) -> Result<()> {
    if timeout_ms.is_some_and(|ms| started.elapsed() > Duration::from_millis(ms.max(1))) {
        return Err(AppError::timeout(format!(
            "search timeout budget exceeded after {stage}"
        )));
    }
    Ok(())
}

/// Dense vector path (requires `query_embedding`).
fn run_vec(
    store: &Store,
    query: &SearchQuery,
    pool: usize,
    filters: &LexFilters,
) -> Result<Vec<SearchHit>> {
    // Vec-only path stays usable when hybrid/lex infrastructure is incomplete.
    let emb = query
        .query_embedding
        .as_deref()
        .ok_or_else(|| AppError::embeddings("vec search requires query_embedding"))?;
    search_vec(store, emb, pool, filters)
}

/// Lexical / FTS path (requires `query_text`).
fn run_lex(
    store: &Store,
    query: &SearchQuery,
    pool: usize,
    filters: &LexFilters,
) -> Result<Vec<SearchHit>> {
    let text = query
        .query_text
        .as_deref()
        .ok_or_else(|| AppError::fts("lex search requires query_text"))?;
    // Prefer fts module (BM25 or TF fallback) with scope filters.
    match fts::search_bm25_with_stemmer(
        store,
        text,
        pool,
        filters,
        Some(query.fts_stemmer.as_str()),
    ) {
        Ok(h) => {
            debug!(count = h.len(), "lex search via db::fts");
            Ok(h)
        }
        Err(e) => {
            warn!(error = %e, "fts::search_bm25 failed; using in-module lex fallback");
            search_lex(store, text, pool, filters, &query.fts_stemmer)
        }
    }
}

/// Hybrid path result: full RRF fusion, or vec-only when lex is unavailable.
enum HybridOutcome {
    Fused(Vec<SearchHit>),
    /// Lex failed; caller finalizes vec hits early (same as previous early-return).
    VecOnly(Vec<SearchHit>),
}

/// Reciprocal rank fusion of vec + lex (requires embedding and query text).
fn run_hybrid(
    store: &Store,
    query: &SearchQuery,
    pool: usize,
    filters: &LexFilters,
    timings: &mut StageTimings,
) -> Result<HybridOutcome> {
    let emb = query
        .query_embedding
        .as_deref()
        .ok_or_else(|| AppError::embeddings("hybrid search requires query_embedding"))?;
    let text = query
        .query_text
        .as_deref()
        .ok_or_else(|| AppError::fts("hybrid search requires query_text"))?;
    let vec_started = Instant::now();
    // Scope before selecting the vector top-k. Filtering a global top-k after
    // ranking can drop every in-project candidate when another project has
    // enough stronger matches; `search_vec` also owns the generation-aware
    // normalized snapshot cache.
    let mut vec_hits = search_vec(store, emb, pool, filters)?;
    stamp_ranks(&mut vec_hits, false);
    timings.vec_ms = Some(elapsed_ms(vec_started));
    let lex_started = Instant::now();
    let mut lex_hits = match fts::search_bm25_with_stemmer(
        store,
        text,
        pool,
        filters,
        Some(query.fts_stemmer.as_str()),
    ) {
        Ok(h) => h,
        Err(e) => {
            warn!(error = %e, "fts::search_bm25 failed in hybrid; lex fallback");
            match search_lex(store, text, pool, filters, &query.fts_stemmer) {
                Ok(h) => h,
                Err(e2) => {
                    // Hybrid incomplete: keep vec results so search still returns hits.
                    warn!(
                        error = %e2,
                        "hybrid lex fallback failed; returning vec-only results"
                    );
                    return Ok(HybridOutcome::VecOnly(vec_hits));
                }
            }
        }
    };
    stamp_ranks(&mut lex_hits, true);
    timings.lex_ms = Some(elapsed_ms(lex_started));
    Ok(HybridOutcome::Fused(fuse_rrf(
        &vec_hits,
        &lex_hits,
        query.rrf_k,
    )))
}

/// Post-process ranked hits: min_score, boosts, diversity, top_k, snippets, token pack.
fn finalize_hits(
    store: &Store,
    mut hits: Vec<SearchHit>,
    query: &SearchQuery,
) -> Result<Vec<SearchHit>> {
    if let Some(min) = query.min_score {
        hits = apply_min_score(hits, min);
    }

    let recency = query
        .recency_half_life_days
        .filter(|days| days.is_finite() && *days > 0.0);
    let boost_query = query
        .query_text
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty());
    // One lightweight batch read serves both recency and field boosts; this
    // used to be two full `get_document` loads per hit.
    let ranking = if recency.is_some() || boost_query.is_some() {
        ranking_fields(store, &hits)?
    } else {
        HashMap::new()
    };

    if let Some(half_life_days) = recency {
        let now = query.now.unwrap_or_else(chrono::Utc::now);
        for hit in &mut hits {
            if let Some(document) = ranking.get(&hit.document_id) {
                let age_days = now
                    .signed_duration_since(document.updated_at)
                    .num_seconds()
                    .max(0) as f64
                    / 86_400.0;
                let freshness = 2f64.powf(-age_days / half_life_days) as f32;
                if hit.score > 0.0 {
                    hit.score *= 1.0 + freshness;
                }
            }
        }
        hits.sort_by(stable_score_order);
    }

    apply_field_boosts(&ranking, &mut hits, boost_query);
    hits.sort_by(stable_score_order);

    let mut seen = HashSet::new();
    let mut duplicate_ids = HashSet::new();
    hits.retain(|hit| {
        if seen.insert(hit.chunk_id.clone()) {
            true
        } else {
            duplicate_ids.insert(hit.chunk_id.clone());
            false
        }
    });
    for hit in &mut hits {
        if duplicate_ids.contains(&hit.chunk_id) {
            hit.explanation
                .get_or_insert_with(SearchExplanation::default)
                .deduplication = Some("duplicate_chunk_id_removed".into());
        }
    }

    let max_per_doc = query.max_chunks_per_document.unwrap_or(usize::MAX);
    match query.diversity {
        Some(DiversityMode::CollapseByDocument) => {
            if max_per_doc > 0 && max_per_doc != usize::MAX {
                hits = collapse_by_document(hits, max_per_doc);
            } else if max_per_doc == usize::MAX {
                // Explicit collapse without cap still collapses to 1 per doc by convention.
                hits = collapse_by_document(hits, 1);
            }
        }
        Some(DiversityMode::Mmr) => {
            let cap = if max_per_doc == usize::MAX {
                3
            } else {
                max_per_doc.max(1)
            };
            // Only the returned prefix matters; refill can make the pool much
            // larger, so avoid selecting a discarded MMR suffix.
            hits = mmr_select(hits, cap, query.top_k);
        }
        None => {
            if let Some(max_per) = query.max_chunks_per_document {
                if max_per > 0 {
                    hits = collapse_by_document(hits, max_per);
                }
            }
        }
    }

    hits.truncate(query.top_k);

    // Snippets only for the returned hits; the refill pool can be thousands.
    let qtext = query.query_text.as_deref();
    for hit in &mut hits {
        if query.snippet_max_chars > 0 && hit.snippet.is_none() {
            hit.snippet = make_snippet(&hit.content, qtext, query.snippet_max_chars);
        }
    }

    attach_context(
        store,
        &mut hits,
        query.context_expansion,
        query.neighbor_chunks,
    )?;

    if let Some(budget) = query.max_context_tokens {
        let packed = crate::search_pack::pack_hits(&hits, budget);
        hits = packed.hits;
    }

    Ok(hits)
}

pub(super) fn stable_score_order(a: &SearchHit, b: &SearchHit) -> std::cmp::Ordering {
    b.score
        .total_cmp(&a.score)
        // uri is the stable natural key across re-ingests; document_id and
        // chunk_id are random UUIDs per ingest, so they only order within one store.
        .then_with(|| a.document_uri.cmp(&b.document_uri))
        .then_with(|| a.document_id.cmp(&b.document_id))
        .then_with(|| a.chunk_index.cmp(&b.chunk_index))
        .then_with(|| a.chunk_id.cmp(&b.chunk_id))
}

/// Document fields used for ranking, without the document body.
struct RankingFields {
    title: String,
    uri: String,
    pinned: bool,
    boost: f64,
    updated_at: chrono::DateTime<chrono::Utc>,
}

/// Ranking fields for every distinct document among `hits`, in one read lock.
fn ranking_fields(store: &Store, hits: &[SearchHit]) -> Result<HashMap<String, RankingFields>> {
    let ids: Vec<&str> = hits
        .iter()
        .map(|hit| hit.document_id.as_str())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let r = store.read()?;
    let mut out = HashMap::with_capacity(ids.len());
    const RANKING_PROJ_COLS: &[&str] = &["title", "uri", "pinned", "boost", "updated_at"];
    for id in ids {
        if let Some(row) = r.get_projected_by_id("documents", id, RANKING_PROJ_COLS)? {
            let updated_at = cell_ts(&row, "updated_at")?;
            out.insert(
                id.to_string(),
                RankingFields {
                    title: cell_string(&row, "title"),
                    uri: cell_string(&row, "uri"),
                    pinned: cell_bool(&row, "pinned", false),
                    boost: cell_f64(&row, "boost", 1.0),
                    updated_at,
                },
            );
        }
    }
    Ok(out)
}

fn apply_field_boosts(
    ranking: &HashMap<String, RankingFields>,
    hits: &mut [SearchHit],
    query: Option<&str>,
) {
    let Some(raw) = query else {
        return;
    };
    let needle = raw.to_lowercase();
    let terms = tokenize(&needle);
    // Per-document checks repeat for every hit of that document: memoize.
    let mut uri_matches: HashMap<&str, bool> = HashMap::new();
    for hit in hits {
        let mut reasons = Vec::new();
        let boostable = hit.score > 0.0;
        if let Some(document) = ranking.get(&hit.document_id) {
            if document.title.trim().eq_ignore_ascii_case(raw) {
                if boostable {
                    hit.score *= 1.35;
                }
                reasons.push("exact_title_boost".into());
            }
            let uri_match = *uri_matches.entry(document.uri.as_str()).or_insert_with(|| {
                if terms.is_empty() {
                    return false;
                }
                let uri = document.uri.to_lowercase();
                terms.iter().all(|term| uri.contains(term.as_str()))
            });
            if uri_match {
                if boostable {
                    hit.score *= 1.15;
                }
                reasons.push("uri_match_boost".into());
            }
            if document.pinned {
                if boostable {
                    hit.score *= 1.20;
                }
                reasons.push("pinned_document_boost".into());
            }
            if (document.boost - 1.0).abs() > f64::EPSILON {
                if boostable {
                    hit.score *= document.boost.max(0.0) as f32;
                }
                reasons.push("document_boost".into());
            }
        }
        if hit
            .heading_path
            .as_ref()
            .is_some_and(|path| path.iter().any(|h| h.to_lowercase().contains(&needle)))
        {
            if boostable {
                hit.score *= 1.15;
            }
            reasons.push("heading_match_boost".into());
        }
        let explanation = hit
            .explanation
            .get_or_insert_with(SearchExplanation::default);
        explanation.reasons.extend(reasons);
    }
}

/// Fuse any number of independently ranked query result lists with RRF.
pub fn fuse_rrf_many(lists: &[Vec<SearchHit>], rrf_k: f32, top_k: usize) -> Vec<SearchHit> {
    let k = if rrf_k > 0.0 { rrf_k } else { DEFAULT_RRF_K };
    let mut fused = HashMap::new();
    for list in lists {
        accumulate_rrf_list(&mut fused, list, k);
    }
    let mut out: Vec<_> = fused
        .into_values()
        .map(|(rrf, mut hit)| {
            hit.score = rrf;
            hit.score_rrf = Some(rrf);
            hit.explanation
                .get_or_insert_with(SearchExplanation::default)
                .reasons
                .push("multi_query_rrf".into());
            hit
        })
        .collect();
    out.sort_by(stable_score_order);
    out.truncate(top_k.min(MAX_TOP_K));
    out
}

/// The per-document chunk cap a search applies for `query`, if any. Callers
/// that fuse several searches use it to hold the fused list to the same cap.
pub fn document_cap(query: &SearchQuery) -> Option<usize> {
    let requested = query.max_chunks_per_document;
    match query.diversity {
        Some(DiversityMode::CollapseByDocument) => match requested {
            None => Some(1),
            Some(0) => None,
            limit => limit,
        },
        Some(DiversityMode::Mmr) => Some(requested.map_or(3, |limit| limit.max(1))),
        None => requested.filter(|limit| *limit > 0),
    }
}

/// Largest neighbor window, in chunks on each side of a hit, that context
/// expansion and `expand_chunks` read.
pub const MAX_NEIGHBOR_RADIUS: u32 = 20;

/// Attach section labels and, when requested, neighbor or parent-section context to hits.
pub fn attach_context(
    store: &Store,
    hits: &mut [SearchHit],
    expansion: Option<ContextExpansion>,
    neighbor_chunks: usize,
) -> Result<()> {
    // Parent ids already expanded by an earlier hit (dedup shared parents).
    let mut expanded_parents: std::collections::HashSet<String> = std::collections::HashSet::new();
    let Some(expansion) = expansion else {
        // Section labels only: one metadata read for all hits, no chunk bodies.
        let ids: Vec<&str> = hits.iter().map(|hit| hit.chunk_id.as_str()).collect();
        let metadata = store.chunk_metadata_by_ids(&ids)?;
        for hit in hits {
            if let Some(json) = metadata.get(&hit.chunk_id) {
                (hit.heading_path, hit.section) = section_metadata(json);
            }
        }
        return Ok(());
    };

    // Parent sections can span a whole document, so those load every chunk
    // body once per document; neighbor windows read only `index ± radius`.
    // Bodies never include embeddings, and section metadata is parsed once.
    type Sectioned = (ChunkBody, Option<Vec<String>>, Option<String>);
    let sectioned = |bodies: Vec<ChunkBody>| -> Vec<Sectioned> {
        bodies
            .into_iter()
            .map(|chunk| {
                let (path, section) = section_metadata(&chunk.metadata_json);
                (chunk, path, section)
            })
            .collect()
    };
    let radius = neighbor_chunks.clamp(1, MAX_NEIGHBOR_RADIUS as usize) as i32;
    let mut chunks_by_document: HashMap<String, Vec<Sectioned>> = HashMap::new();
    let mut window: Vec<Sectioned>;
    for hit in hits {
        let chunks: &Vec<Sectioned> = match expansion {
            ContextExpansion::ParentSection | ContextExpansion::Parent => {
                if !chunks_by_document.contains_key(&hit.document_id) {
                    let loaded = sectioned(store.list_chunk_bodies_for_document(&hit.document_id)?);
                    chunks_by_document.insert(hit.document_id.clone(), loaded);
                }
                &chunks_by_document[&hit.document_id]
            }
            ContextExpansion::Neighbors => {
                window = sectioned(store.list_chunk_bodies_in_range(
                    &hit.document_id,
                    hit.chunk_index.saturating_sub(radius),
                    hit.chunk_index.saturating_add(radius),
                )?);
                &window
            }
        };
        let Some((current, heading_path, section)) =
            chunks.iter().find(|(c, _, _)| c.id == hit.chunk_id)
        else {
            continue;
        };
        hit.heading_path = heading_path.clone();
        hit.section = section.clone();

        let selected: Vec<&Sectioned> = match expansion {
            ContextExpansion::Neighbors => chunks
                .iter()
                .filter(|(c, _, _)| (c.chunk_index - current.chunk_index).abs() <= radius)
                .collect(),
            ContextExpansion::ParentSection => chunks
                .iter()
                .filter(|(_, path, _)| heading_path.is_some() && path == heading_path)
                .collect(),
            ContextExpansion::Parent => {
                match chunk_parent_id(current) {
                    Some(parent_id) if expanded_parents.insert(parent_id.clone()) => {
                        let family: Vec<&Sectioned> = chunks
                            .iter()
                            .filter(|(c, _, _)| {
                                c.id == parent_id
                                    || chunk_parent_id(c).as_deref() == Some(parent_id.as_str())
                            })
                            .collect();
                        // A dangling parent id (stale link, parent in another
                        // document) falls back to the hit's own body below.
                        family
                    }
                    // Parent already returned by an earlier hit, or no stored
                    // parent (pre-v17 rows, single-chunk sections): keep self.
                    _ => Vec::new(),
                }
            }
        };
        let selected: Vec<&Sectioned> = if selected.is_empty() {
            chunks
                .iter()
                .filter(|(c, _, _)| c.id == current.id)
                .collect()
        } else {
            selected
        };
        hit.context = Some(
            selected
                .iter()
                .map(|(chunk, heading_path, section)| SearchContextChunk {
                    chunk_id: chunk.id.clone(),
                    chunk_index: chunk.chunk_index,
                    content: chunk.content.clone(),
                    heading_path: heading_path.clone(),
                    section: section.clone(),
                })
                .collect(),
        );
        hit.content = selected
            .iter()
            .map(|(c, _, _)| c.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
    }
    Ok(())
}

pub(super) fn section_metadata(metadata_json: &str) -> (Option<Vec<String>>, Option<String>) {
    let value = serde_json::from_str::<serde_json::Value>(metadata_json).ok();
    let heading_path = value
        .as_ref()
        .and_then(|v| v.get("heading_path"))
        .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
        .filter(|v| !v.is_empty());
    let section = value
        .as_ref()
        .and_then(|v| v.get("section"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .filter(|v| !v.is_empty());
    (heading_path, section)
}

fn scope_filters(query: &SearchQuery) -> super::fts::LexFilters {
    super::fts::LexFilters {
        document_id: query.document_id.clone(),
        wing: query.wing.clone(),
        room: query.room.clone(),
        layer: query.layer.clone(),
        source_file: query.source_file.clone(),
        include_archived: query.include_archived,
        ..Default::default()
    }
}

/// Greedy MMR: λ * score − (1−λ) * max Jaccard similarity to selected hits.
fn mmr_select(hits: Vec<SearchHit>, max_per_doc: usize, limit: usize) -> Vec<SearchHit> {
    use std::collections::HashSet;

    if hits.is_empty() || limit == 0 {
        return Vec::new();
    }
    let lambda = 0.7f32;
    let token_sets: Vec<HashSet<String>> = hits
        .iter()
        .map(|h| tokenize(&h.content).into_iter().collect())
        .collect();

    // `max_sim[i]` is hit i's highest similarity to anything selected so far;
    // each round folds in only the newest pick: O(limit * pool), not
    // O(limit^2 * pool). Candidates are scanned in rank order so score ties
    // resolve deterministically to the better-ranked hit.
    let mut max_sim = vec![0.0f32; hits.len()];
    let mut available = vec![true; hits.len()];
    let mut selected: Vec<usize> = Vec::new();
    let mut per_doc: HashMap<&str, usize> = HashMap::new();

    while selected.len() < limit {
        let mut best: Option<(usize, f32)> = None;
        for i in (0..hits.len()).filter(|&i| available[i]) {
            let count = per_doc
                .get(hits[i].document_id.as_str())
                .copied()
                .unwrap_or(0);
            if count >= max_per_doc {
                continue;
            }
            let mmr = lambda * hits[i].score - (1.0 - lambda) * max_sim[i];
            if best.is_none_or(|(_, best_score)| mmr > best_score) {
                best = Some((i, mmr));
            }
        }
        let Some((pick, _)) = best else { break };
        available[pick] = false;
        *per_doc.entry(hits[pick].document_id.as_str()).or_insert(0) += 1;
        selected.push(pick);
        for i in (0..hits.len()).filter(|&i| available[i]) {
            max_sim[i] = max_sim[i].max(jaccard(&token_sets[i], &token_sets[pick]));
        }
    }

    let mut slots: Vec<Option<SearchHit>> = hits.into_iter().map(Some).collect();
    selected
        .into_iter()
        .filter_map(|i| slots[i].take())
        .collect()
}

fn jaccard(a: &std::collections::HashSet<String>, b: &std::collections::HashSet<String>) -> f32 {
    let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let inter = small.iter().filter(|token| large.contains(*token)).count();
    let union = a.len() + b.len() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f32 / union as f32
    }
}

/// Number of unique candidates that survive a document cap, before prompt packing.
/// This cheap check deliberately avoids running boosts/MMR/expansion repeatedly.
fn diversity_capacity(hits: &[SearchHit], query: &SearchQuery) -> Option<usize> {
    let cap = match query.diversity {
        Some(DiversityMode::Mmr) => query
            .max_chunks_per_document
            .filter(|cap| *cap != usize::MAX)
            .unwrap_or(3)
            .max(1),
        Some(DiversityMode::CollapseByDocument) => match query.max_chunks_per_document {
            None | Some(usize::MAX) => 1,
            Some(0) => return None,
            Some(cap) => cap,
        },
        None => query.max_chunks_per_document.filter(|cap| *cap > 0)?,
    };
    let mut ids = HashSet::new();
    let mut per_doc = HashMap::new();
    for hit in hits {
        if query.min_score.is_some_and(|min| hit.score < min) || !ids.insert(&hit.chunk_id) {
            continue;
        }
        let count = per_doc.entry(&hit.document_id).or_insert(0usize);
        *count = (*count + 1).min(cap);
    }
    Some(per_doc.values().sum())
}

fn candidate_pool_size(top_k: usize) -> usize {
    top_k
        .saturating_mul(CANDIDATE_MULTIPLIER)
        .max(CANDIDATE_FLOOR)
}

// ---------------------------------------------------------------------------
// Vector search
// ---------------------------------------------------------------------------

static VECTOR_SNAPSHOTS: OnceLock<Mutex<HashMap<usize, Arc<VectorSnapshot>>>> = OnceLock::new();

#[derive(Debug)]
struct VectorSnapshot {
    generation: u64,
    chunks: Vec<VectorSnapshotChunk>,
}

#[derive(Debug, Clone)]
struct VectorSnapshotChunk {
    id: String,
    document_id: String,
    chunk_index: i32,
    char_start: i32,
    char_end: i32,
    metadata_json: String,
    /// `chunks.embedding_digest`: lets a refresh reuse this normalized vector
    /// when the stored embedding is unchanged.
    embedding_hash: i64,
    /// Normalized vector, shared by reference across snapshot refreshes so an
    /// unchanged chunk is never copied.
    vector: Arc<[f32]>,
}

/// Documents a vector search may return. Titles and uris are read only for
/// the hits that are returned.
enum VectorDocumentScope {
    /// Every document except these. Used when the scope is only low-cardinality
    /// filters (status, layer, kind) that match most of the corpus, so the
    /// complement is the small side (typically the archived and tombstoned
    /// documents); listing the matching side would read most of the corpus on
    /// every query.
    Excluding(HashSet<String>),
    /// Exactly these documents: a selective filter applies, or the scope
    /// matches at most half the corpus.
    Only(HashSet<String>),
}

impl VectorDocumentScope {
    fn contains(&self, document_id: &str) -> bool {
        match self {
            Self::Excluding(ids) => !ids.contains(document_id),
            Self::Only(ids) => ids.contains(document_id),
        }
    }

    /// Add the documents of chunks without a document row to an exclusion
    /// set (no-op for `Only`, which lists existing documents).
    fn exclude_orphan_documents(&mut self, store: &Store) -> Result<()> {
        if let Self::Excluding(ids) = self {
            let r = store.read()?;
            let mut candidate_docs = HashSet::new();
            r.scan_each_projected("chunks", &["document_id"], |row| {
                if let Some(doc_id) = cell_str(row, "document_id") {
                    candidate_docs.insert(doc_id.to_string());
                }
                Ok(true)
            })?;
            for doc_id in candidate_docs {
                if !r.exists_by_id("documents", &doc_id)? {
                    ids.insert(doc_id);
                }
            }
        }
        Ok(())
    }

    fn only_ids(&self) -> Option<&HashSet<String>> {
        match self {
            Self::Excluding(_) => None,
            Self::Only(ids) => Some(ids),
        }
    }

    fn scope_cache_tag(&self) -> u64 {
        fn fnv1a(bytes: &[u8], mut h: u64) -> u64 {
            for &b in bytes {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x100_0000_01b3);
            }
            h
        }
        match self {
            Self::Excluding(ex) => {
                if ex.is_empty() {
                    return 0x554e_4649_4c54_4552;
                }
                let mut sorted: Vec<&str> = ex.iter().map(String::as_str).collect();
                sorted.sort_unstable();
                let mut h = 0xcbf2_9ce4_8422_2325u64 ^ 0xE1;
                for s in sorted {
                    h = fnv1a(s.as_bytes(), h);
                    h = fnv1a(&[0xff], h);
                }
                h
            }
            Self::Only(only) => {
                let mut sorted: Vec<&str> = only.iter().map(String::as_str).collect();
                sorted.sort_unstable();
                let mut h = 0xcbf2_9ce4_8422_2325u64 ^ 0x01;
                for s in sorted {
                    h = fnv1a(s.as_bytes(), h);
                    h = fnv1a(&[0xff], h);
                }
                h
            }
        }
    }
}

struct CachedDiskVecScope {
    manifest_generation: u64,
    scope_key: (String, Vec<String>),
    documents: VectorDocumentScope,
    scope_tag: u64,
    /// Pre-built sorted `Vec<String>` ONLY when `only_ids.len() <= 4096` (for Fast Path 1).
    small_only_ids: Option<Vec<String>>,
}

fn disk_vec_scope_cache() -> &'static Mutex<HashMap<usize, Vec<Arc<CachedDiskVecScope>>>> {
    static CACHE: OnceLock<Mutex<HashMap<usize, Vec<Arc<CachedDiskVecScope>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn get_or_load_disk_vec_scope(
    store: &Store,
    r: &impl LinReader,
    eng: &lin::disk::DiskEngine,
    filters: &LexFilters,
) -> Result<Arc<CachedDiskVecScope>> {
    let manifest_gen = eng.manifest.generation;
    let scope_key = filters.scope_where_clause("d.id");
    let cacheable = !eng.has_active_savepoint();
    let bkey = store.backend_key();

    if cacheable
        && let Ok(guard) = disk_vec_scope_cache().lock()
        && let Some(entries) = guard.get(&bkey)
        && let Some(found) = entries
            .iter()
            .find(|e| e.manifest_generation == manifest_gen && e.scope_key == scope_key)
    {
        return Ok(Arc::clone(found));
    }

    let documents = load_vector_documents(r, filters)?;
    let scope_tag = documents.scope_cache_tag();
    let small_only_ids = documents.only_ids().and_then(|ids| {
        if ids.len() <= 4096 {
            let mut v: Vec<String> = ids.iter().cloned().collect();
            v.sort_unstable();
            Some(v)
        } else {
            None
        }
    });
    let built = Arc::new(CachedDiskVecScope {
        manifest_generation: manifest_gen,
        scope_key,
        documents,
        scope_tag,
        small_only_ids,
    });

    if cacheable && let Ok(mut guard) = disk_vec_scope_cache().lock() {
        let entries = guard.entry(bkey).or_default();
        entries.retain(|e| e.manifest_generation == manifest_gen);
        if entries.len() >= 16 {
            entries.remove(0);
        }
        entries.push(Arc::clone(&built));
    }
    Ok(built)
}

fn search_vec_disk_v2(
    store: &Store,
    normalized_query: &[f32],
    top_k: usize,
    filters: &LexFilters,
) -> Result<Option<Vec<SearchHit>>> {
    let mut cached_scope = {
        let r = store.read()?;
        let Some(eng) = r.disk_v2() else {
            return Ok(None);
        };
        get_or_load_disk_vec_scope(store, &r, eng, filters)?
    };
    let mut orphan_override: Option<VectorDocumentScope> = None;

    for attempt in 0..2 {
        let r = store.read()?;
        let Some(eng) = r.disk_v2() else {
            return Ok(None);
        };
        if orphan_override.is_none() && cached_scope.manifest_generation != eng.manifest.generation
        {
            cached_scope = get_or_load_disk_vec_scope(store, &r, eng, filters)?;
        }
        let docs_ref: &VectorDocumentScope =
            orphan_override.as_ref().unwrap_or(&cached_scope.documents);
        let unfiltered = matches!(docs_ref, VectorDocumentScope::Excluding(ex) if ex.is_empty());
        let only_refs: Option<Vec<&str>> = if orphan_override.is_none() {
            cached_scope
                .small_only_ids
                .as_ref()
                .map(|v| v.iter().map(String::as_str).collect())
        } else {
            docs_ref.only_ids().and_then(|ids| {
                (ids.len() <= 4096).then(|| ids.iter().map(String::as_str).collect())
            })
        };
        let scope_tag = Some(if orphan_override.is_none() {
            cached_scope.scope_tag
        } else {
            docs_ref.scope_cache_tag()
        });

        let winners = eng.search_vectors_out_of_core(
            "chunks",
            "embedding",
            "document_id",
            normalized_query,
            top_k,
            unfiltered,
            only_refs.as_deref(),
            scope_tag,
            |doc_id| docs_ref.contains(doc_id),
        )?;

        let mut doc_cache: HashMap<String, Option<(String, String)>> =
            HashMap::with_capacity(winners.len());
        let mut hits = Vec::with_capacity(winners.len());
        let mut missing_document = false;

        for (score, chunk_row) in winners {
            let doc_id = cell_string(&chunk_row, "document_id");
            let doc_meta = if let Some(cached) = doc_cache.get(&doc_id) {
                cached.clone()
            } else {
                let fetched = r
                    .get_projected_by_id("documents", &doc_id, &["title", "uri"])?
                    .map(|drow| (cell_string(&drow, "title"), cell_string(&drow, "uri")));
                doc_cache.insert(doc_id.clone(), fetched.clone());
                fetched
            };
            let Some((title, uri)) = doc_meta else {
                missing_document = true;
                continue;
            };
            let meta_json =
                cell_nonempty_string(&chunk_row, "metadata_json").unwrap_or_else(|| "{}".into());
            let (heading_path, section) = section_metadata(&meta_json);
            hits.push(SearchHit {
                chunk_id: cell_string(&chunk_row, "id"),
                document_id: doc_id,
                document_title: title,
                document_uri: uri,
                chunk_index: cell_i64(&chunk_row, "chunk_index", 0) as i32,
                content: cell_string(&chunk_row, "content"),
                score,
                score_vec: Some(score),
                score_lex: None,
                score_rrf: None,
                score_rerank: None,
                snippet: None,
                char_start: Some(cell_i64(&chunk_row, "char_start", 0) as i32),
                char_end: Some(cell_i64(&chunk_row, "char_end", 0) as i32),
                heading_path,
                section,
                context: None,
                explanation: None,
                rank_vec: None,
                rank_lex: None,
            });
        }
        drop(r);

        if !missing_document || docs_ref.only_ids().is_some() || attempt == 1 {
            return Ok(Some(hits));
        }
        let mut cloned_docs = match &cached_scope.documents {
            VectorDocumentScope::Excluding(ex) => VectorDocumentScope::Excluding(ex.clone()),
            VectorDocumentScope::Only(on) => VectorDocumentScope::Only(on.clone()),
        };
        cloned_docs.exclude_orphan_documents(store)?;
        orphan_override = Some(cloned_docs);
    }
    Ok(Some(Vec::new()))
}

fn search_vec(
    store: &Store,
    query_embedding: &[f32],
    top_k: usize,
    filters: &LexFilters,
) -> Result<Vec<SearchHit>> {
    if top_k == 0 || query_embedding.is_empty() {
        return Ok(Vec::new());
    }

    let Some(normalized_query) = normalized_vector(query_embedding) else {
        return Ok(Vec::new());
    };

    if let Some(disk_hits) = search_vec_disk_v2(store, &normalized_query, top_k, filters)? {
        return Ok(disk_hits);
    }

    let (snapshot, mut documents) = vector_search_inputs(store, filters)?;
    let ranked = rank_vector_candidates(&snapshot, &documents, &normalized_query, top_k);
    let (hits, missing_document) = hydrate_vector_hits(store, &snapshot, ranked)?;
    if !missing_document || documents.only_ids().is_some() {
        return Ok(hits);
    }
    // The database-wide snapshot keeps chunks whose document row is missing
    // (orphans). An exclusion set admits them; they hold ranking slots and are
    // dropped at hydration. Exclude them and rank again so `top_k` real hits
    // remain.
    documents.exclude_orphan_documents(store)?;
    let ranked = rank_vector_candidates(&snapshot, &documents, &normalized_query, top_k);
    Ok(hydrate_vector_hits(store, &snapshot, ranked)?.0)
}

fn rank_vector_candidates(
    snapshot: &VectorSnapshot,
    documents: &VectorDocumentScope,
    normalized_query: &[f32],
    top_k: usize,
) -> Vec<RankedVectorCandidate> {
    let mut heap: BinaryHeap<Reverse<RankedVectorCandidate>> =
        BinaryHeap::with_capacity(top_k.saturating_add(1));

    for (ordinal, chunk) in snapshot.chunks.iter().enumerate() {
        if !documents.contains(&chunk.document_id) || chunk.vector.len() != normalized_query.len() {
            continue;
        }
        let embedding = &chunk.vector;
        let score = normalized_query
            .iter()
            .zip(embedding.iter())
            .map(|(left, right)| left * right)
            .sum::<f32>()
            .clamp(-1.0, 1.0);
        let candidate = RankedVectorCandidate {
            score,
            ordinal,
            snapshot_index: ordinal,
        };
        if heap.len() < top_k {
            heap.push(Reverse(candidate));
        } else if heap.peek().is_some_and(|lowest| candidate > lowest.0) {
            heap.pop();
            heap.push(Reverse(candidate));
        }
    }
    let mut ranked = heap
        .into_iter()
        .map(|candidate| candidate.0)
        .collect::<Vec<_>>();
    ranked.sort_by(|left, right| right.cmp(left));
    ranked
}

#[derive(Debug)]
struct RankedVectorCandidate {
    score: f32,
    ordinal: usize,
    snapshot_index: usize,
}

impl PartialEq for RankedVectorCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.score.total_cmp(&other.score) == Ordering::Equal && self.ordinal == other.ordinal
    }
}

impl Eq for RankedVectorCandidate {}

impl PartialOrd for RankedVectorCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RankedVectorCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score
            .total_cmp(&other.score)
            // Stable order wins score ties.
            .then_with(|| other.ordinal.cmp(&self.ordinal))
    }
}

fn vector_search_inputs(
    store: &Store,
    filters: &LexFilters,
) -> Result<(Arc<VectorSnapshot>, VectorDocumentScope)> {
    let r = store.read()?;
    let generation = fts::chunks_generation(&r)?;
    // Read live: metadata-only writes (placement, archive, restore) change the
    // scope membership without advancing the chunk generation.
    let documents = load_vector_documents(&r, filters)?;
    let key = store.backend_key();
    // A database-wide snapshot already built for this generation serves any
    // scope: `search_vec` skips chunks whose document is outside the scope.
    let global = cached_snapshot(vector_snapshots(), key, generation)?;
    let snapshot = match global {
        Some(snapshot) => snapshot,
        None if has_selective_vector_scope(filters) => {
            let scope = filters.scope_where_clause("d.id");
            let scoped = scoped_vector_snapshots()
                .lock()
                .map_err(|error| AppError::db(format!("vector snapshot lock poisoned: {error}")))?
                .get(&key)
                .filter(|entry| {
                    entry.scope == scope
                        && entry.snapshot.generation == generation
                        && documents
                            .only_ids()
                            .is_some_and(|ids| ids.iter().all(|id| entry.documents.contains(id)))
                })
                .map(|entry| entry.snapshot.clone());
            match scoped {
                Some(snapshot) => snapshot,
                None => {
                    let previous_scoped = scoped_vector_snapshots()
                        .lock()
                        .map_err(|error| {
                            AppError::db(format!("vector snapshot lock poisoned: {error}"))
                        })?
                        .get(&key)
                        .map(|entry| (entry.scope == scope, entry.snapshot.clone()));
                    let global_previous = vector_snapshots()
                        .lock()
                        .map_err(|error| {
                            AppError::db(format!("vector snapshot lock poisoned: {error}"))
                        })?
                        .get(&key)
                        .cloned();
                    let previous = match (previous_scoped, global_previous) {
                        (Some((true, same_scope)), _) => Some(same_scope),
                        (_, Some(global)) => Some(global),
                        (Some((false, other_scope)), None) => Some(other_scope),
                        (None, None) => None,
                    };
                    let snapshot = Arc::new(match previous {
                        Some(previous) => {
                            refresh_vector_snapshot(&r, &previous, generation, Some(filters))?
                        }
                        None => build_vector_snapshot_with_filters(&r, generation, Some(filters))?,
                    });
                    scoped_vector_snapshots()
                        .lock()
                        .map_err(|error| {
                            AppError::db(format!("vector snapshot lock poisoned: {error}"))
                        })?
                        .insert(
                            key,
                            ScopedVectorSnapshot {
                                scope,
                                documents: documents.only_ids().cloned().unwrap_or_default(),
                                snapshot: snapshot.clone(),
                            },
                        );
                    snapshot
                }
            }
        }
        None => {
            let previous = vector_snapshots()
                .lock()
                .map_err(|error| AppError::db(format!("vector snapshot lock poisoned: {error}")))?
                .get(&key)
                .cloned();
            let snapshot = Arc::new(match previous {
                Some(previous) => refresh_vector_snapshot(&r, &previous, generation, None)?,
                None => build_vector_snapshot(&r, generation)?,
            });
            vector_snapshots()
                .lock()
                .map_err(|error| AppError::db(format!("vector snapshot lock poisoned: {error}")))?
                .insert(key, snapshot.clone());
            snapshot
        }
    };
    Ok((snapshot, documents))
}

fn has_selective_vector_scope(filters: &LexFilters) -> bool {
    [
        filters.document_id.as_deref(),
        filters.wing.as_deref(),
        filters.room.as_deref(),
        filters.uri.as_deref(),
        filters.source_file.as_deref(),
    ]
    .into_iter()
    .any(|value| value.is_some_and(|value| !value.trim().is_empty()))
}

fn vector_snapshots() -> &'static Mutex<HashMap<usize, Arc<VectorSnapshot>>> {
    VECTOR_SNAPSHOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The last scoped search's snapshot, with the scope it was built for.
struct ScopedVectorSnapshot {
    /// Scope clause plus binds.
    scope: (String, Vec<String>),
    /// Documents in scope when the snapshot was built.
    documents: HashSet<String>,
    snapshot: Arc<VectorSnapshot>,
}

fn scoped_vector_snapshots() -> &'static Mutex<HashMap<usize, ScopedVectorSnapshot>> {
    static SCOPED: OnceLock<Mutex<HashMap<usize, ScopedVectorSnapshot>>> = OnceLock::new();
    SCOPED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_snapshot(
    cache: &Mutex<HashMap<usize, Arc<VectorSnapshot>>>,
    key: usize,
    generation: u64,
) -> Result<Option<Arc<VectorSnapshot>>> {
    Ok(cache
        .lock()
        .map_err(|error| AppError::db(format!("vector snapshot lock poisoned: {error}")))?
        .get(&key)
        .filter(|snapshot| snapshot.generation == generation)
        .cloned())
}

fn chunk_embedding_digest(row: &lin::Row) -> i64 {
    if let Some(digest) = cell_i64_opt(row, "embedding_digest") {
        return digest;
    }
    if let Some(json) = cell_str(row, "embedding_json").filter(|s| !s.is_empty()) {
        return super::store::embedding_digest(json);
    }
    if let Some(vec) = cell_arc_vec(row, "embedding") {
        return embedding_digest_vec(&vec);
    }
    0
}

fn extract_normalized_vector(row: &lin::Row) -> Result<Arc<[f32]>> {
    if let Some(raw) = cell_arc_vec(row, "embedding") {
        let normalized = normalized_vector(&raw).unwrap_or_else(|| vec![0.0; raw.len()]);
        return Ok(normalized.into());
    }
    if let Some(json) = cell_str(row, "embedding_json").filter(|s| !s.is_empty()) {
        let raw: Vec<f32> = serde_json::from_str(json)?;
        let normalized = normalized_vector(&raw).unwrap_or_else(|| vec![0.0; raw.len()]);
        return Ok(normalized.into());
    }
    Ok(Arc::from([] as [f32; 0]))
}

fn sort_snapshot_chunks(chunks: &mut [VectorSnapshotChunk]) {
    chunks.sort_by(|a, b| {
        a.document_id
            .cmp(&b.document_id)
            .then_with(|| a.chunk_index.cmp(&b.chunk_index))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn matching_document_ids_for_filters(
    r: &impl LinReader,
    filters: &LexFilters,
) -> Result<HashSet<String>> {
    if let Some(doc_id) = filters
        .document_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut out = HashSet::new();
        if let Some(row) = r.get_by_id("documents", doc_id)?
            && filters.matches_document_row(&row)
        {
            out.insert(doc_id.to_string());
        }
        return Ok(out);
    }
    if let Some(uri) = filters
        .uri
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let rows = r.find_by_eq("documents", "uri", uri)?;
        return Ok(rows
            .into_iter()
            .filter(|row| filters.matches_document_row(row))
            .filter_map(|row| cell_str(&row, "id").map(str::to_string))
            .collect());
    }
    if let Some(src) = filters
        .source_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let rows = r.find_by_eq("documents", "source_file", src)?;
        return Ok(rows
            .into_iter()
            .filter(|row| filters.matches_document_row(row))
            .filter_map(|row| cell_str(&row, "id").map(str::to_string))
            .collect());
    }
    if let (Some(wing), Some(room)) = (
        filters
            .wing
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        filters
            .room
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        let pred = lin::query::pred::and(
            lin::query::pred::eq("wing", wing),
            lin::query::pred::eq("room", room),
        );
        let rows = r.query_filter("documents", Some(pred), None)?;
        return Ok(rows
            .into_iter()
            .filter(|row| filters.matches_document_row(row))
            .filter_map(|row| cell_str(&row, "id").map(str::to_string))
            .collect());
    }
    const DOC_FILTER_COLS: &[&str] = &[
        "id",
        "status",
        "wing",
        "room",
        "layer",
        "kind",
        "uri",
        "source_file",
    ];
    let active_single_indexed = [
        ("wing", filters.wing.as_deref()),
        ("room", filters.room.as_deref()),
        ("layer", filters.layer.as_deref()),
        ("kind", filters.kind.as_deref()),
    ];
    let non_empty_count = active_single_indexed
        .iter()
        .filter(|(_, v)| v.map(str::trim).is_some_and(|s| !s.is_empty()))
        .count();
    for (field, maybe_val) in active_single_indexed {
        if let Some(val) = maybe_val.map(str::trim).filter(|s| !s.is_empty()) {
            let mut ids = HashSet::new();
            // Zero-`Row` fast path when filtering by a single indexed column + active status!
            if non_empty_count == 1
                && filters
                    .document_id
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
                && filters
                    .uri
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
                && filters
                    .source_file
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
            {
                r.for_each_by_eq_str3(
                    "documents",
                    field,
                    val,
                    "id",
                    "status",
                    None,
                    |id_opt, st_opt, _| {
                        let Some(id) = id_opt.filter(|s| !s.is_empty()) else {
                            return Ok(true);
                        };
                        if !filters.include_archived {
                            let st = st_opt.filter(|s| !s.is_empty()).unwrap_or("active");
                            if st == "archived" || st == "tombstone" {
                                return Ok(true);
                            }
                        }
                        ids.insert(id.to_string());
                        Ok(true)
                    },
                )?;
                return Ok(ids);
            }
            r.for_each_by_eq_projected("documents", field, val, Some(DOC_FILTER_COLS), |row| {
                if filters.matches_document_row(row)
                    && let Some(id) = cell_str(row, "id")
                {
                    ids.insert(id.to_string());
                }
                Ok(true)
            })?;
            return Ok(ids);
        }
    }
    let mut ids = HashSet::new();
    r.scan_each_projected("documents", DOC_FILTER_COLS, |row| {
        if filters.matches_document_row(row)
            && let Some(id) = cell_str(row, "id")
        {
            ids.insert(id.to_string());
        }
        Ok(true)
    })?;
    Ok(ids)
}

fn build_vector_snapshot(r: &impl LinReader, generation: u64) -> Result<VectorSnapshot> {
    build_vector_snapshot_with_filters(r, generation, None)
}

fn build_vector_snapshot_with_filters(
    r: &impl LinReader,
    generation: u64,
    filters: Option<&LexFilters>,
) -> Result<VectorSnapshot> {
    let mut chunks = Vec::new();
    match filters {
        Some(filters) => {
            let doc_ids = matching_document_ids_for_filters(r, filters)?;
            for doc_id in &doc_ids {
                let rows = r.find_by_eq("chunks", "document_id", doc_id.as_str())?;
                for row in &rows {
                    chunks.push(VectorSnapshotChunk {
                        id: cell_string(row, "id"),
                        document_id: cell_string(row, "document_id"),
                        chunk_index: cell_i64(row, "chunk_index", 0) as i32,
                        char_start: cell_i64(row, "char_start", 0) as i32,
                        char_end: cell_i64(row, "char_end", 0) as i32,
                        metadata_json: cell_nonempty_string(row, "metadata_json")
                            .unwrap_or_else(|| "{}".into()),
                        embedding_hash: chunk_embedding_digest(row),
                        vector: extract_normalized_vector(row)?,
                    });
                }
            }
        }
        None => {
            // No join: database-wide snapshot is a function of chunk generation alone.
            r.scan_each("chunks", |row| {
                chunks.push(VectorSnapshotChunk {
                    id: cell_string(row, "id"),
                    document_id: cell_string(row, "document_id"),
                    chunk_index: cell_i64(row, "chunk_index", 0) as i32,
                    char_start: cell_i64(row, "char_start", 0) as i32,
                    char_end: cell_i64(row, "char_end", 0) as i32,
                    metadata_json: cell_nonempty_string(row, "metadata_json")
                        .unwrap_or_else(|| "{}".into()),
                    embedding_hash: chunk_embedding_digest(row),
                    vector: extract_normalized_vector(row)?,
                });
                Ok(true)
            })?;
        }
    }
    sort_snapshot_chunks(&mut chunks);
    Ok(VectorSnapshot { generation, chunks })
}

/// Bring a database-wide snapshot up to `generation` without re-normalizing
/// unchanged vectors.
fn refresh_vector_snapshot(
    r: &impl LinReader,
    previous: &VectorSnapshot,
    generation: u64,
    filters: Option<&LexFilters>,
) -> Result<VectorSnapshot> {
    struct Listed {
        id: String,
        document_id: String,
        chunk_index: i32,
        char_start: i32,
        char_end: i32,
        metadata_json: String,
        embedding_hash: i64,
    }
    if filters.is_none()
        && let Some(documents) = fts::changed_documents_since(r, previous.generation, generation)?
    {
        return refresh_changed_documents(r, previous, generation, &documents);
    }

    let mut listed = Vec::new();
    match filters {
        Some(filters) => {
            let doc_ids = matching_document_ids_for_filters(r, filters)?;
            for doc_id in &doc_ids {
                let rows = r.find_by_eq("chunks", "document_id", doc_id.as_str())?;
                for row in &rows {
                    listed.push(Listed {
                        id: cell_string(row, "id"),
                        document_id: cell_string(row, "document_id"),
                        chunk_index: cell_i64(row, "chunk_index", 0) as i32,
                        char_start: cell_i64(row, "char_start", 0) as i32,
                        char_end: cell_i64(row, "char_end", 0) as i32,
                        metadata_json: cell_nonempty_string(row, "metadata_json")
                            .unwrap_or_else(|| "{}".into()),
                        embedding_hash: chunk_embedding_digest(row),
                    });
                }
            }
        }
        None => {
            r.scan_each("chunks", |row| {
                listed.push(Listed {
                    id: cell_string(row, "id"),
                    document_id: cell_string(row, "document_id"),
                    chunk_index: cell_i64(row, "chunk_index", 0) as i32,
                    char_start: cell_i64(row, "char_start", 0) as i32,
                    char_end: cell_i64(row, "char_end", 0) as i32,
                    metadata_json: cell_nonempty_string(row, "metadata_json")
                        .unwrap_or_else(|| "{}".into()),
                    embedding_hash: chunk_embedding_digest(row),
                });
                Ok(true)
            })?;
        }
    }
    listed.sort_by(|a, b| {
        a.document_id
            .cmp(&b.document_id)
            .then_with(|| a.chunk_index.cmp(&b.chunk_index))
            .then_with(|| a.id.cmp(&b.id))
    });

    let reusable: HashMap<&str, &VectorSnapshotChunk> = previous
        .chunks
        .iter()
        .map(|chunk| (chunk.id.as_str(), chunk))
        .collect();
    let changed: Vec<&str> = listed
        .iter()
        .filter(|row| {
            reusable
                .get(row.id.as_str())
                .is_none_or(|old| old.embedding_hash != row.embedding_hash)
        })
        .map(|row| row.id.as_str())
        .collect();
    if changed.len() * 2 > listed.len() {
        return build_vector_snapshot_with_filters(r, generation, filters);
    }

    let parsed = parse_vectors(r, &changed)?;

    let mut chunks = Vec::with_capacity(listed.len());
    for row in listed {
        let vector = match parsed.get(&row.id) {
            Some(vector) => vector.clone(),
            None => match reusable.get(row.id.as_str()) {
                Some(old) => old.vector.clone(),
                None => continue,
            },
        };
        chunks.push(VectorSnapshotChunk {
            id: row.id,
            document_id: row.document_id,
            chunk_index: row.chunk_index,
            char_start: row.char_start,
            char_end: row.char_end,
            metadata_json: row.metadata_json,
            embedding_hash: row.embedding_hash,
            vector,
        });
    }
    Ok(VectorSnapshot { generation, chunks })
}

/// Extract and normalize the stored vectors of `ids`.
fn parse_vectors<S: AsRef<str>>(
    r: &impl LinReader,
    ids: &[S],
) -> Result<HashMap<String, Arc<[f32]>>> {
    let mut parsed: HashMap<String, Arc<[f32]>> = HashMap::with_capacity(ids.len());
    for id in ids {
        if let Some(row) = r.get_by_id("chunks", id.as_ref())? {
            parsed.insert(id.as_ref().to_string(), extract_normalized_vector(&row)?);
        }
    }
    Ok(parsed)
}

/// Database-wide refresh from the change log: keep every chunk of documents
/// not in `documents`, and re-read (reusing vectors by id + digest) only the
/// chunks of `documents`.
fn refresh_changed_documents(
    r: &impl LinReader,
    previous: &VectorSnapshot,
    generation: u64,
    documents: &HashSet<String>,
) -> Result<VectorSnapshot> {
    let mut listed: Vec<VectorSnapshotChunk> = Vec::new();
    let mut digests: Vec<(usize, Option<Arc<[f32]>>)> = Vec::new();
    let reusable: HashMap<&str, &VectorSnapshotChunk> = previous
        .chunks
        .iter()
        .filter(|chunk| documents.contains(&chunk.document_id))
        .map(|chunk| (chunk.id.as_str(), chunk))
        .collect();
    for doc_id in documents {
        let rows = r.find_by_eq("chunks", "document_id", doc_id.as_str())?;
        for row in &rows {
            let chunk = VectorSnapshotChunk {
                id: cell_string(row, "id"),
                document_id: cell_string(row, "document_id"),
                chunk_index: cell_i64(row, "chunk_index", 0) as i32,
                char_start: cell_i64(row, "char_start", 0) as i32,
                char_end: cell_i64(row, "char_end", 0) as i32,
                metadata_json: cell_nonempty_string(row, "metadata_json")
                    .unwrap_or_else(|| "{}".into()),
                embedding_hash: chunk_embedding_digest(row),
                vector: Arc::from([] as [f32; 0]),
            };
            let reused = reusable
                .get(chunk.id.as_str())
                .filter(|old| old.embedding_hash == chunk.embedding_hash)
                .map(|old| old.vector.clone());
            digests.push((listed.len(), reused));
            listed.push(chunk);
        }
    }
    let changed: Vec<&str> = digests
        .iter()
        .filter(|(_, reused)| reused.is_none())
        .map(|(index, _)| listed[*index].id.as_str())
        .collect();
    let mut parsed = parse_vectors(r, &changed)?;
    let mut fresh = Vec::with_capacity(listed.len());
    for ((_, reused), mut chunk) in digests.into_iter().zip(listed) {
        chunk.vector = match reused {
            Some(vector) => vector,
            None => match parsed.remove(&chunk.id) {
                Some(vector) => vector,
                None => continue,
            },
        };
        fresh.push(chunk);
    }
    let mut chunks: Vec<VectorSnapshotChunk> = previous
        .chunks
        .iter()
        .filter(|chunk| !documents.contains(&chunk.document_id))
        .cloned()
        .chain(fresh)
        .collect();
    sort_snapshot_chunks(&mut chunks);
    Ok(VectorSnapshot { generation, chunks })
}

fn load_vector_documents(r: &impl LinReader, filters: &LexFilters) -> Result<VectorDocumentScope> {
    if has_selective_vector_scope(filters) {
        return Ok(VectorDocumentScope::Only(
            matching_document_ids_for_filters(r, filters)?,
        ));
    }
    let (where_sql, _) = filters.scope_where_clause("d.id");
    if where_sql.strip_prefix("WHERE ").is_none() {
        return Ok(VectorDocumentScope::Excluding(HashSet::new()));
    }
    let has_layer = filters
        .layer
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let has_kind = filters
        .kind
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());

    // Fast O(#archived) secondary-index path when only the default active-status filter applies!
    if !has_layer && !has_kind && !filters.include_archived {
        let total = r.count_all("documents")?;
        if total == 0 {
            return Ok(VectorDocumentScope::Excluding(HashSet::new()));
        }
        let mut excluded: HashSet<String> = HashSet::new();
        for dead_status in ["archived", "tombstone"] {
            r.for_each_by_eq_projected("documents", "status", dead_status, Some(&["id"]), |row| {
                if let Some(id) = cell_str(row, "id") {
                    excluded.insert(id.to_string());
                }
                Ok(true)
            })?;
        }
        let matching_count = total.saturating_sub(excluded.len());
        if matching_count * 2 > total {
            return Ok(VectorDocumentScope::Excluding(excluded));
        }
    }

    let mut matching_ids = Vec::new();
    let mut excluded_ids = Vec::new();
    r.scan_each_projected(
        "documents",
        &[
            "id",
            "status",
            "wing",
            "room",
            "layer",
            "kind",
            "uri",
            "source_file",
        ],
        |row| {
            if let Some(id) = cell_str(row, "id") {
                if filters.matches_document_row(row) {
                    matching_ids.push(id.to_string());
                } else {
                    excluded_ids.push(id.to_string());
                }
            }
            Ok(true)
        },
    )?;
    let total = matching_ids.len() + excluded_ids.len();
    if matching_ids.len() * 2 <= total {
        Ok(VectorDocumentScope::Only(
            matching_ids.into_iter().collect(),
        ))
    } else {
        Ok(VectorDocumentScope::Excluding(
            excluded_ids.into_iter().collect(),
        ))
    }
}

fn normalized_vector(vector: &[f32]) -> Option<Vec<f32>> {
    if vector.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let norm = vector
        .iter()
        .map(|&value| {
            let v = f64::from(value);
            v * v
        })
        .sum::<f64>()
        .sqrt();
    (norm.is_finite() && norm > 0.0).then(|| {
        vector
            .iter()
            .map(|&value| (f64::from(value) / norm) as f32)
            .collect()
    })
}

fn hydrate_vector_hits(
    store: &Store,
    snapshot: &VectorSnapshot,
    ranked: Vec<RankedVectorCandidate>,
) -> Result<(Vec<SearchHit>, bool)> {
    let ids: Vec<&str> = ranked
        .iter()
        .map(|candidate| snapshot.chunks[candidate.snapshot_index].id.as_str())
        .collect();
    let document_ids: Vec<&str> = ranked
        .iter()
        .map(|candidate| {
            snapshot.chunks[candidate.snapshot_index]
                .document_id
                .as_str()
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let mut contents: HashMap<String, String> = HashMap::with_capacity(ids.len());
    let mut documents: HashMap<String, (String, String)> =
        HashMap::with_capacity(document_ids.len());
    {
        let r = store.read()?;
        for id in ids {
            if let Some(row) = r.get_by_id("chunks", id)? {
                contents.insert(id.to_string(), cell_string(&row, "content"));
            }
        }
        for doc_id in document_ids {
            if let Some(row) = r.get_by_id("documents", doc_id)? {
                documents.insert(
                    doc_id.to_string(),
                    (cell_string(&row, "title"), cell_string(&row, "uri")),
                );
            }
        }
    }
    let mut hits = Vec::with_capacity(ranked.len());
    let mut missing_document = false;
    for candidate in ranked {
        let chunk = &snapshot.chunks[candidate.snapshot_index];
        let Some((title, uri)) = documents.get(&chunk.document_id) else {
            missing_document = true;
            continue;
        };
        // A chunk replaced after the snapshot was taken has no row left.
        let Some(content) = contents.remove(&chunk.id) else {
            continue;
        };
        let (heading_path, section) = section_metadata(&chunk.metadata_json);
        hits.push(SearchHit {
            chunk_id: chunk.id.clone(),
            document_id: chunk.document_id.clone(),
            document_title: title.clone(),
            document_uri: uri.clone(),
            chunk_index: chunk.chunk_index,
            content,
            score: candidate.score,
            score_vec: Some(candidate.score),
            score_lex: None,
            score_rrf: None,
            score_rerank: None,
            snippet: None,
            char_start: Some(chunk.char_start),
            char_end: Some(chunk.char_end),
            heading_path,
            section,
            context: None,
            explanation: None,
            rank_vec: None,
            rank_lex: None,
        });
    }
    Ok((hits, missing_document))
}

// ---------------------------------------------------------------------------
// Lexical search (delegates to db::fts: BM25 or TF fallback)
// ---------------------------------------------------------------------------

fn search_lex(
    store: &Store,
    query_text: &str,
    top_k: usize,
    filters: &LexFilters,
    _fts_stemmer: &str,
) -> Result<Vec<SearchHit>> {
    if top_k == 0 || query_text.trim().is_empty() {
        return Ok(Vec::new());
    }

    let hits = fts::search_tf_fallback(store, query_text, top_k, filters)?;
    debug!(count = hits.len(), "lex search via db::fts (TF fallback)");
    Ok(hits)
}

/// Lowercase alphanumeric tokens (simple, language-agnostic).
fn tokenize(text: &str) -> Vec<String> {
    fts::tokenize(text)
}

// ---------------------------------------------------------------------------
// RRF fusion
// ---------------------------------------------------------------------------

/// Reciprocal rank fusion of two pre-ranked hit lists.
///
/// `score_rrf(d) = Σ 1 / (k + rank_i(d))` over lists that contain `d`.
/// Primary `score` becomes the fused RRF value; `score_vec` / `score_lex` are
/// preserved from the source lists when present.
pub fn fuse_rrf(vec_hits: &[SearchHit], lex_hits: &[SearchHit], rrf_k: f32) -> Vec<SearchHit> {
    let k = if rrf_k > 0.0 { rrf_k } else { DEFAULT_RRF_K };

    // chunk_id -> accumulated RRF + best partial hit
    let mut fused: HashMap<String, (f32, SearchHit)> = HashMap::new();

    accumulate_rrf_list(&mut fused, vec_hits, k);
    accumulate_rrf_list(&mut fused, lex_hits, k);

    let mut out: Vec<SearchHit> = fused
        .into_values()
        .map(|(rrf, mut hit)| {
            hit.score_rrf = Some(rrf);
            hit.score = rrf;
            hit
        })
        .collect();

    out.sort_by(stable_score_order);
    out
}

fn accumulate_rrf_list(fused: &mut HashMap<String, (f32, SearchHit)>, hits: &[SearchHit], k: f32) {
    for (rank0, hit) in hits.iter().enumerate() {
        let rank = (rank0 + 1) as f32;
        let contrib = 1.0 / (k + rank);
        fused
            .entry(hit.chunk_id.clone())
            .and_modify(|(rrf, existing)| {
                *rrf += contrib;
                merge_score_fields(existing, hit);
            })
            .or_insert_with(|| {
                let mut base = hit.clone();
                // Clear rrf until final write; primary will be set after full fusion.
                base.score_rrf = None;
                (contrib, base)
            });
    }
}

fn merge_score_fields(dst: &mut SearchHit, src: &SearchHit) {
    if dst.score_vec.is_none() {
        dst.score_vec = src.score_vec;
    }
    if dst.score_lex.is_none() {
        dst.score_lex = src.score_lex;
    }
    if dst.rank_vec.is_none() {
        dst.rank_vec = src.rank_vec;
    }
    if dst.rank_lex.is_none() {
        dst.rank_lex = src.rank_lex;
    }
    // Prefer longer content / filled offsets if somehow missing.
    if dst.char_start.is_none() {
        dst.char_start = src.char_start;
    }
    if dst.char_end.is_none() {
        dst.char_end = src.char_end;
    }
    if dst.heading_path.is_none() {
        dst.heading_path = src.heading_path.clone();
    }
    if dst.section.is_none() {
        dst.section = src.section.clone();
    }
    if dst.document_title.is_empty() && !src.document_title.is_empty() {
        dst.document_title = src.document_title.clone();
    }
    if dst.document_uri.is_empty() && !src.document_uri.is_empty() {
        dst.document_uri = src.document_uri.clone();
    }
}

// ---------------------------------------------------------------------------
// Diversity + min_score + snippets
// ---------------------------------------------------------------------------

/// Keep at most `max_per_doc` hits per `document_id`, preserving rank order.
pub fn collapse_by_document(hits: Vec<SearchHit>, max_per_doc: usize) -> Vec<SearchHit> {
    if max_per_doc == 0 {
        return Vec::new();
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::with_capacity(hits.len());
    for hit in hits {
        let n = counts.entry(hit.document_id.clone()).or_insert(0);
        if *n < max_per_doc {
            *n += 1;
            out.push(hit);
        }
    }
    out
}

/// Drop hits with primary `score` strictly below `min_score`.
pub fn apply_min_score(hits: Vec<SearchHit>, min_score: f32) -> Vec<SearchHit> {
    hits.into_iter().filter(|h| h.score >= min_score).collect()
}

/// Build a short excerpt around the first query-term match (or content prefix).
pub fn make_snippet(content: &str, query: Option<&str>, max_chars: usize) -> Option<String> {
    if content.is_empty() || max_chars == 0 {
        return None;
    }

    let mut anchor = 0usize;
    if let Some(q) = query {
        // Lowercasing can change byte lengths (`İ` → `i̇`), so offsets found in
        // the lowered text are mapped back through each char's lowered start.
        let mut lower_content = String::with_capacity(content.len());
        let mut lower_starts = Vec::new();
        for ch in content.chars() {
            lower_starts.push(lower_content.len());
            lower_content.extend(ch.to_lowercase());
        }
        for term in tokenize(q) {
            if term.is_empty() {
                continue;
            }
            if let Some(byte_pos) = lower_content.find(&term) {
                anchor = lower_starts
                    .partition_point(|&start| start <= byte_pos)
                    .saturating_sub(1);
                break;
            }
        }
    }

    // Center a window of max_chars around the anchor when possible.
    let total = content.chars().count();
    let half = max_chars / 2;
    let start = anchor.saturating_sub(half);
    let end = (start + max_chars).min(total);
    let start = end.saturating_sub(max_chars);

    let byte_at = |char_index: usize| {
        content
            .char_indices()
            .nth(char_index)
            .map_or(content.len(), |(byte, _)| byte)
    };
    let mut snippet = String::with_capacity(max_chars * 4 + 6);
    if start > 0 {
        snippet.push('…');
    }
    snippet.push_str(&content[byte_at(start)..byte_at(end)]);
    if end < total {
        snippet.push('…');
    }
    if snippet.is_empty() {
        None
    } else {
        Some(snippet)
    }
}

#[cfg(test)]
mod tests;

fn chunk_parent_id(chunk: &ChunkBody) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(&chunk.metadata_json)
        .ok()
        .and_then(|v| v.get("parent_chunk_id")?.as_str().map(str::to_string))
        .filter(|v| !v.is_empty())
}
