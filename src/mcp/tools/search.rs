//! Search, packing and retrieval helpers tool parameters.

use super::*;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

// --- Search / packing ---

/// Parameters for `search`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct SearchParams {
    /// Natural-language query to embed and rank against chunks.
    pub query: String,
    /// Max hits to return (defaults to config `RAG_DEFAULT_TOP_K`).
    #[serde(default)]
    pub top_k: Option<u32>,
    /// Optional filter: only search chunks of this document id.
    #[serde(default)]
    pub document_id: Option<String>,
    /// Search backend: `lex` | `vec` | `hybrid` (defaults to `RAG_DEFAULT_SEARCH_MODE`).
    #[serde(default)]
    pub mode: Option<String>,
    /// Drop hits whose primary score is strictly below this threshold.
    #[serde(default)]
    pub min_score: Option<f32>,
    /// Filter: only documents with this wing.
    #[serde(default)]
    pub wing: Option<String>,
    /// Filter: only documents with this room.
    #[serde(default)]
    pub room: Option<String>,
    /// Filter: only documents with this layer (`raw`, `wiki`, …).
    #[serde(default)]
    pub layer: Option<String>,
    /// Filter: exact `source_file` provenance match.
    #[serde(default)]
    pub source_file: Option<String>,
    /// When true, include archived/tombstone documents (default false).
    #[serde(default)]
    pub include_archived: Option<bool>,
    /// Result diversity: `mmr` | `collapse_by_document`.
    #[serde(default)]
    pub diversity: Option<String>,
    /// Alias for document-level grouping. `document` selects collapse_by_document.
    #[serde(default)]
    pub group_by: Option<String>,
    /// Optional exponential freshness boost in days. Disabled when omitted.
    #[serde(default)]
    pub recency_half_life_days: Option<f64>,
    /// Complete citation-block budget including headers and expansion (~chars/4; 0 returns no hits).
    #[serde(default)]
    pub max_context_tokens: Option<u32>,
    /// Cap retained chunks per document under diversity (default `RAG_MAX_CHUNKS_PER_DOC`).
    #[serde(default)]
    pub max_chunks_per_document: Option<u32>,
    /// Optional source context: `neighbors`, `parent_section`, or `parent`.
    #[serde(default)]
    pub context_expansion: Option<String>,
    /// Chunks on each side for neighbor expansion (default 1, at most 20).
    #[serde(default)]
    pub neighbor_chunks: Option<u32>,
    /// End-to-end synchronous retrieval budget (default 5000 ms).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// RRF constant `k` in `1 / (k + rank)` for hybrid fusion (default 60).
    #[serde(default)]
    pub rrf_k: Option<f32>,
    /// When true and `RAG_RERANK_PROVIDER` is configured, rerank the candidate
    /// pool (`RAG_RERANK_TOP_N`) before returning `top_k` hits. Provider errors
    /// fall back to the un-reranked ranking. Default false.
    #[serde(default)]
    pub rerank: Option<bool>,
    /// When true, the server asks the chat LLM for query variants and fuses
    /// per-variant searches with RRF (`RAG_QUERY_REWRITE_*`). LLM errors fall
    /// back to plain search. Default false.
    #[serde(default)]
    pub rewrite: Option<bool>,
    /// When true, the server embeds an LLM-written hypothetical answer passage
    /// and fuses it as an extra dense leg (`RAG_HYDE_*`; vec/hybrid only). LLM
    /// errors fall back to plain search. Default false.
    #[serde(default)]
    pub hyde: Option<bool>,
}

/// Explicit multi-query rewrite/RRF. Callers provide rewrites; no LLM is invoked by default.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct MultiQuerySearchParams {
    /// Original query followed by optional deterministic/manual rewrites.
    pub queries: Vec<String>,
    #[serde(default)]
    pub top_k: Option<u32>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub wing: Option<String>,
    #[serde(default)]
    pub room: Option<String>,
    #[serde(default)]
    pub layer: Option<String>,
    #[serde(default)]
    pub source_file: Option<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// When true and `RAG_RERANK_PROVIDER` is configured, rerank the fused
    /// candidate pool before returning `top_k` hits (fallback keeps the fused
    /// ranking). Default false.
    #[serde(default)]
    pub rerank: Option<bool>,
}

/// Parameters for `pack_context`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct PackContextParams {
    /// Ranked search hits to pack (highest score first).
    pub hits: Vec<PackHitParams>,
    /// Complete citation-block budget including headers and expansion (~chars/4; 0 yields empty).
    /// Defaults to `RAG_MAX_CONTEXT_TOKENS`; actual tokenizer counts may differ.
    #[serde(default)]
    pub max_tokens: Option<u32>,
    /// Optional source context: `neighbors`, `parent_section`, or `parent`.
    #[serde(default)]
    pub context_expansion: Option<String>,
    /// Chunks on each side for neighbor expansion (default 1, at most 20).
    #[serde(default)]
    pub neighbor_chunks: Option<u32>,
    /// Return a local retrieval `trace` with spans and source versions.
    #[serde(default)]
    pub include_trace: Option<bool>,
    /// With a trace, also persist it into `eval_traces`.
    #[serde(default)]
    pub persist_trace: Option<bool>,
    /// A prior search trace to extend (implies `include_trace`).
    #[serde(default)]
    pub prior_trace: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct MultiGetParams {
    pub document_ids: Vec<String>,
    #[serde(default)]
    pub include_chunks: Option<bool>,
    /// Per-document chunk cap when `include_chunks=true` (default 100, hard cap 500).
    /// One call also has an 8 MiB aggregate chunk-text budget.
    #[serde(default)]
    pub chunk_limit: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct FindSimilarParams {
    pub document_id: String,
    #[serde(default)]
    pub top_k: Option<u32>,
    #[serde(default)]
    pub wing: Option<String>,
    #[serde(default)]
    pub room: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ExpandChunksParams {
    pub document_id: String,
    pub chunk_index: i32,
    #[serde(default)]
    pub radius: Option<u32>,
}

/// Parameters for `reembed_document`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ReembedDocumentParams {
    /// Document primary key whose chunks should be re-embedded with the live config.
    pub document_id: String,
}
