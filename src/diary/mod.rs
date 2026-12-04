//! Per-agent chronological diary notes and session checkpoints.
//!
//! Diary documents use `layer=diary`, `kind=diary`, wing `agents/<name>`,
//! room `<agent_name>`. Content is stored verbatim (no summarize on write).

use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::diagnostics::StatusReport;
use uuid::Uuid;

use crate::chunking::{Chunker, from_config};
use crate::config::Config;
use crate::db::Store;
use crate::embeddings::EmbeddingProvider;
use crate::error::{AppError, Result};
use crate::models::{
    Chunk, DiaryEntry, Document, DrawerListItem, OpsLogEntry, WakeUpSchemaSnippet,
};
use crate::util::content_hash;

/// Most diary entries one read or wake-up returns.
const MAX_DIARY_ENTRIES: usize = 100;
/// Most pinned documents one wake-up returns.
const MAX_PINNED_DOCS: usize = 200;

/// Session bootstrap payload for `wake_up` (MemPalace parity).
///
/// Combines store [`StatusReport`], recent diary notes, pinned documents, and
/// an optional schema document (only when already present — not auto-seeded).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WakeUpReport {
    pub status: StatusReport,
    /// Recent diary entries for the requested agent (or all agents when unscoped).
    #[serde(default)]
    pub diary: Vec<DiaryEntry>,
    /// Pinned active documents (list order: boost desc, updated_at desc).
    #[serde(default)]
    pub pinned: Vec<DrawerListItem>,
    /// Schema conventions document when `schema://agents` (or layer=schema) exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<WakeUpSchemaSnippet>,
    /// Agent name used for diary scope (`None` = all diary entries).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

/// Document layer for agent diary notes.
pub const LAYER_DIARY: &str = crate::models::Layer::Diary.as_str();
/// Document kind for diary entries.
/// Must equal `DocumentKind::Diary` (checked by a test); a `const` needs the literal.
pub const KIND_DIARY: &str = "diary";
/// Legacy room name; new writes use `room = agent_name` for list filters.
pub const ROOM_DIARY: &str = "diary";

/// Result of writing a diary entry (includes embed/graph stats).
#[derive(Debug, Clone, Serialize)]
pub struct DiaryWriteResult {
    pub entry: DiaryEntry,
    pub chunk_count: usize,
    pub node_id: String,
    pub edge_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ops_log_id: Option<String>,
}

/// Result of `checkpoint`: always one ops_log row; optional diary write.
#[derive(Debug, Clone, Serialize)]
pub struct CheckpointResult {
    /// Session summary (verbatim).
    pub summary: String,
    /// Agent recorded on the ops_log / diary when provided.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    /// Appended ops_log row (`op=checkpoint`).
    pub ops_log: OpsLogEntry,
    /// Present when diary content was written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diary: Option<DiaryWriteResult>,
}

/// Normalize agent name: trim, lowercase, collapse unsafe path chars.
///
/// Empty after normalize → error.
pub fn normalize_agent_name(raw: &str) -> Result<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Err(AppError::invalid("agent_name must be non-empty"));
    }
    let mut out = String::with_capacity(s.len());
    let mut prev_sep = false;
    for ch in s.chars() {
        let ok = ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.';
        if ok {
            out.push(ch);
            prev_sep = false;
        } else if !prev_sep {
            out.push('_');
            prev_sep = true;
        }
    }
    let out = out.trim_matches('_').to_string();
    if out.is_empty() {
        return Err(AppError::invalid(
            "agent_name must contain at least one alphanumeric character",
        ));
    }
    if out.len() > 128 {
        return Err(AppError::invalid("agent_name exceeds 128 characters"));
    }
    Ok(out)
}

/// Wing placement for an agent diary: `agents/<name>`.
pub fn agent_wing(agent_name: &str) -> String {
    format!("agents/{agent_name}")
}

#[derive(Debug, Clone)]
pub struct DiaryWriteCommand {
    pub agent_name: String,
    pub content: String,
    pub wing: Option<String>,
    pub topic: Option<String>,
    pub title: Option<String>,
    pub log_ops: bool,
}

/// Write a verbatim diary entry for `agent_name`.
///
/// Stores a new document each call (`layer=diary`, `kind=diary`, wing
/// `agents/<name>` unless `wing` override, room = agent name). Chunks + embeds.
/// Appends `ops_log` with `op=diary_write` unless `log_ops` is false.
pub async fn diary_write(
    store: &Store,
    embedder: &Arc<dyn EmbeddingProvider>,
    config: &Config,
    command: DiaryWriteCommand,
) -> Result<DiaryWriteResult> {
    let agent = normalize_agent_name(&command.agent_name)?;
    let body = command.content.trim();
    if body.is_empty() {
        return Err(AppError::invalid("diary content must be non-empty"));
    }

    let topic = command
        .topic
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("general")
        .to_string();
    let wing = command
        .wing
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| agent_wing(&agent));
    let now = Utc::now();
    let hash = content_hash(body);
    let short = &hash[..12.min(hash.len())];
    let stamp = now.format("%Y%m%d_%H%M%S%.3f");
    let uri = format!("diary://{agent}/{stamp}-{short}");
    let title = command
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{topic} @ {}", now.format("%Y-%m-%d %H:%M UTC")));

    let meta = serde_json::json!({
        "agent_name": agent,
        "topic": topic,
        "type": "diary_entry",
    });

    let document_id = Uuid::new_v4().to_string();
    // Convention (store list_diary_entries / wake_up): wing=agents/<name>, room=<name>.
    let doc = Document {
        id: document_id.clone(),
        uri: uri.clone(),
        title: title.clone(),
        content: body.to_string(),
        metadata_json: meta.to_string(),
        created_at: now,
        updated_at: now,
        wing: Some(wing.clone()),
        room: Some(agent.clone()),
        source_file: None,
        layer: LAYER_DIARY.into(),
        kind: KIND_DIARY.into(),
        content_hash: Some(hash),
        ..Default::default()
    };

    let _embedding_guard = store
        .corpus_lane()
        .try_embedding_write_guard(config, "diary write")?;
    let chunks = build_diary_chunks(embedder, config, &doc).await?;
    let chunk_count = chunks.len();
    let write = crate::util::blocking_section(|| {
        store.documents().write_document_atomic(
            &doc,
            None,
            crate::db::store::DocumentDerivedWrite::ReplaceChunksAndGraph(&chunks),
        )
    })?;
    let node_id = write.node_id.unwrap_or_default();
    let edge_count = write.edge_count;

    let mut ops_log_id = None;
    if command.log_ops {
        let written = crate::util::blocking_section(|| {
            store.ops_log().append(
                &OpsLogEntry::new(
                    "diary_write",
                    "DIARY",
                    format!("diary entry for agent '{agent}' topic={topic}"),
                )
                .at(now)
                .entity(Some(document_id.clone()), KIND_DIARY)
                .payload(
                    serde_json::json!({
                        "agent_name": agent,
                        "topic": topic,
                        "uri": uri,
                        "wing": wing,
                    })
                    .to_string(),
                )
                .agent(Some(agent.clone())),
            )
        })?;
        ops_log_id = Some(written.id);
    }

    Ok(DiaryWriteResult {
        entry: DiaryEntry {
            id: document_id,
            agent_name: agent,
            title,
            content: body.to_string(),
            wing,
            content_hash: doc.content_hash,
            created_at: now,
            updated_at: now,
        },
        chunk_count,
        node_id,
        edge_count,
        ops_log_id,
    })
}

/// Read recent diary entries for an agent (newest first).
///
/// Uses [`Store::list_diary_entries`] (`kind=diary`, wing `agents/<name>` or room).
pub fn diary_read(store: &Store, agent_name: &str, last_n: usize) -> Result<Vec<DiaryEntry>> {
    let agent = normalize_agent_name(agent_name)?;
    let limit = last_n.clamp(1, MAX_DIARY_ENTRIES);
    store.documents().list_diary_entries(Some(&agent), limit)
}

/// Session bootstrap: status + recent diary + pinned docs + optional schema snippet.
///
/// Does **not** auto-create `schema://agents` (only includes schema when present).
pub fn wake_up(
    store: &Store,
    status: StatusReport,
    agent_name: Option<&str>,
    diary_limit: usize,
    pinned_limit: usize,
) -> Result<WakeUpReport> {
    let agent_scope = match agent_name {
        Some(a) if !a.trim().is_empty() => Some(normalize_agent_name(a)?),
        _ => None,
    };
    let diary_limit = diary_limit.clamp(1, MAX_DIARY_ENTRIES);
    let pinned_limit = pinned_limit.clamp(1, MAX_PINNED_DOCS);

    let diary = store
        .documents()
        .list_diary_entries(agent_scope.as_deref(), diary_limit)?;
    let pinned_docs = store.documents().list_pinned_documents(pinned_limit)?;
    let pinned: Vec<DrawerListItem> = pinned_docs.iter().map(DrawerListItem::from).collect();

    let schema = store
        .documents()
        .get_schema_document()?
        .map(|d| WakeUpSchemaSnippet::from_document(&d));

    Ok(WakeUpReport {
        status,
        diary,
        pinned,
        schema,
        agent_name: agent_scope,
    })
}

/// Session checkpoint: append `ops_log` with summary; optionally write diary.
///
/// When `diary` is non-empty, also calls [`diary_write`] (with its own ops_log).
/// `agent_name` defaults to `"agent"` only when diary content is present.
pub async fn checkpoint(
    store: &Store,
    embedder: &Arc<dyn EmbeddingProvider>,
    config: &Config,
    summary: &str,
    diary: Option<&str>,
    agent_name: Option<&str>,
) -> Result<CheckpointResult> {
    let summary = summary.trim();
    if summary.is_empty() {
        return Err(AppError::invalid("checkpoint summary must be non-empty"));
    }

    let agent_opt = match agent_name {
        Some(a) if !a.trim().is_empty() => Some(normalize_agent_name(a)?),
        _ => None,
    };

    let diary_body = diary.map(str::trim).filter(|s| !s.is_empty());

    let diary_result = if let Some(body) = diary_body {
        let agent = agent_opt.clone().unwrap_or_else(|| "agent".to_string());
        Some(
            diary_write(
                store,
                embedder,
                config,
                DiaryWriteCommand {
                    agent_name: agent,
                    content: body.to_string(),
                    wing: None,
                    topic: Some("session-checkpoint".into()),
                    title: Some(format!(
                        "checkpoint: {}",
                        crate::util::first_line(summary, 80)
                    )),
                    log_ops: true,
                },
            )
            .await?,
        )
    } else {
        None
    };

    let agent_for_log = agent_opt
        .clone()
        .or_else(|| diary_result.as_ref().map(|d| d.entry.agent_name.clone()));

    let mut payload = serde_json::json!({
        "summary": summary,
        "has_diary": diary_result.is_some(),
    });
    if let Some(ref d) = diary_result {
        payload["diary_id"] = serde_json::Value::String(d.entry.id.clone());
        payload["diary_uri"] =
            serde_json::Value::String(format!("diary://{}/{}", d.entry.agent_name, d.entry.id));
    }

    let ops_log = crate::util::blocking_section(|| {
        store.ops_log().append(&OpsLogEntry {
            entity_id: diary_result.as_ref().map(|d| d.entry.id.clone()),
            entity_kind: diary_result.as_ref().map(|_| KIND_DIARY.to_string()),
            ..OpsLogEntry::new("checkpoint", "CKPT", summary.to_string())
                .payload(payload.to_string())
                .agent(agent_for_log.clone())
        })
    })?;

    Ok(CheckpointResult {
        summary: summary.to_string(),
        agent_name: agent_for_log,
        ops_log,
        diary: diary_result,
    })
}

async fn build_diary_chunks(
    embedder: &Arc<dyn EmbeddingProvider>,
    config: &Config,
    doc: &Document,
) -> Result<Vec<Chunk>> {
    let chunker = from_config(config.chunk_size, config.chunk_overlap);
    let pieces: Vec<(String, i32, i32)> = Chunker::chunk(&chunker, &doc.content);
    if pieces.is_empty() {
        return Ok(Vec::new());
    }
    let texts: Vec<String> = pieces.iter().map(|(c, _, _)| c.clone()).collect();
    let embeddings = crate::embeddings::embed_exact(embedder.as_ref(), &texts).await?;
    let mut chunks = Vec::with_capacity(pieces.len());
    for (i, ((content, char_start, char_end), embedding)) in
        pieces.into_iter().zip(embeddings).enumerate()
    {
        chunks.push(Chunk {
            id: Uuid::new_v4().to_string(),
            document_id: doc.id.clone(),
            chunk_index: i as i32,
            content,
            embedding,
            char_start,
            char_end,
            metadata_json: "{}".into(),
        });
    }
    Ok(chunks)
}

#[cfg(test)]
mod tests {
    #[test]
    fn diary_kind_constant_matches_document_kind() {
        assert_eq!(
            super::KIND_DIARY,
            crate::models::DocumentKind::Diary.as_str()
        );
    }

    use super::*;
    use crate::embeddings::MockEmbedder;
    use crate::testkit::test_config;

    #[test]
    fn normalize_agent_name_rules() {
        assert_eq!(normalize_agent_name("Claude").unwrap(), "claude");
        assert_eq!(
            normalize_agent_name("  cursor-ide  ").unwrap(),
            "cursor-ide"
        );
        assert_eq!(normalize_agent_name("My Agent").unwrap(), "my_agent");
        assert!(normalize_agent_name("   ").is_err());
        assert!(normalize_agent_name("@@@").is_err());
    }

    #[tokio::test]
    async fn diary_write_read_roundtrip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("diary.duckdb");
        let store = crate::testkit::open_test_store(&path).expect("open");
        let dims = 32usize;
        let config = test_config(path, dims);
        let embedder: Arc<dyn EmbeddingProvider> = Arc::new(MockEmbedder::new(dims));

        let w1 = diary_write(
            &store,
            &embedder,
            &config,
            DiaryWriteCommand {
                agent_name: "Claude".into(),
                content: "noticed the FTS index was empty".into(),
                wing: None,
                topic: Some("observations".into()),
                title: None,
                log_ops: true,
            },
        )
        .await
        .expect("write1");
        assert_eq!(w1.entry.agent_name, "claude");
        assert_eq!(w1.entry.wing, "agents/claude");
        assert!(w1.chunk_count >= 1);
        assert!(w1.ops_log_id.is_some());

        let w2 = diary_write(
            &store,
            &embedder,
            &config,
            DiaryWriteCommand {
                agent_name: "claude".into(),
                content: "second note same agent".into(),
                wing: None,
                topic: None,
                title: None,
                log_ops: true,
            },
        )
        .await
        .expect("write2");
        assert_ne!(w1.entry.id, w2.entry.id);

        let w3 = diary_write(
            &store,
            &embedder,
            &config,
            DiaryWriteCommand {
                agent_name: "claude".into(),
                content: "custom wing note".into(),
                wing: Some("custom/wings/claude".into()),
                topic: Some("custom".into()),
                title: None,
                log_ops: true,
            },
        )
        .await
        .expect("write3");
        assert_eq!(w3.entry.wing, "custom/wings/claude");

        let read = diary_read(&store, "CLAUDE", 10).expect("read");
        assert!(read.len() >= 2);
        assert!(read.iter().any(|e| e.id == w2.entry.id));
        assert!(
            read.iter()
                .any(|e| e.content == "noticed the FTS index was empty")
        );

        let ops = store.ops_log().list_ops_log(10).unwrap();
        assert!(ops.iter().any(|o| o.op == "diary_write"));
    }

    #[tokio::test]
    async fn checkpoint_ops_log_and_optional_diary() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("ckpt.duckdb");
        let store = crate::testkit::open_test_store(&path).expect("open");
        let dims = 32usize;
        let config = test_config(path, dims);
        let embedder: Arc<dyn EmbeddingProvider> = Arc::new(MockEmbedder::new(dims));

        let r1 = checkpoint(
            &store,
            &embedder,
            &config,
            "session mid-point: wired hybrid search",
            None,
            Some("worker"),
        )
        .await
        .expect("ckpt1");
        assert_eq!(r1.ops_log.op, "checkpoint");
        assert_eq!(r1.ops_log.message, "session mid-point: wired hybrid search");
        assert_eq!(r1.agent_name.as_deref(), Some("worker"));
        assert!(r1.diary.is_none());

        let r2 = checkpoint(
            &store,
            &embedder,
            &config,
            "end of session: diary + ops",
            Some("wrapped hybrid search and left tests green"),
            Some("worker"),
        )
        .await
        .expect("ckpt2");
        assert!(r2.diary.is_some());
        let d = r2.diary.as_ref().unwrap();
        assert_eq!(d.entry.agent_name, "worker");
        assert!(d.entry.content.contains("hybrid search"));

        let read = diary_read(&store, "worker", 5).unwrap();
        assert_eq!(read.len(), 1);

        let ops = store.ops_log().list_ops_log(20).unwrap();
        let ckpts: Vec<_> = ops.iter().filter(|o| o.op == "checkpoint").collect();
        assert_eq!(ckpts.len(), 2);
        assert!(ops.iter().any(|o| o.op == "diary_write"));
    }

    #[tokio::test]
    async fn checkpoint_rejects_empty_summary() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("empty.duckdb");
        let store = crate::testkit::open_test_store(&path).expect("open");
        let dims = 8usize;
        let config = test_config(path, dims);
        let embedder: Arc<dyn EmbeddingProvider> = Arc::new(MockEmbedder::new(dims));
        let err = checkpoint(&store, &embedder, &config, "  ", None, None)
            .await
            .expect_err("empty");
        assert!(err.to_string().contains("summary"));
    }

    #[tokio::test]
    async fn wake_up_status_diary_pinned_optional_schema() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("wake.duckdb");
        let store = crate::testkit::open_test_store(&path).expect("open");
        let dims = 32usize;
        let config = test_config(path, dims);
        let embedder: Arc<dyn EmbeddingProvider> = Arc::new(MockEmbedder::new(dims));

        diary_write(
            &store,
            &embedder,
            &config,
            DiaryWriteCommand {
                agent_name: "alice".into(),
                content: "session start notes".into(),
                wing: None,
                topic: None,
                title: None,
                log_ops: true,
            },
        )
        .await
        .expect("diary");

        let now = Utc::now();
        store
            .documents()
            .upsert_document(&Document {
                id: "pin-1".into(),
                uri: "wiki://pinned".into(),
                title: "Pinned page".into(),
                content: "important".into(),
                metadata_json: "{}".into(),
                created_at: now,
                updated_at: now,
                layer: "wiki".into(),
                kind: "wiki".into(),
                pinned: true,
                boost: 3.0,
                ..Default::default()
            })
            .unwrap();

        let status = StatusReport {
            storage_capabilities: crate::storage::duckdb_capability_names(),
            backend: "duckdb".into(),
            schema_version: 4,
            fts_ready: false,
            fts_dirty: false,
            fts_generation_gap: None,
            fts_rebuild_count: 0,
            fts_stale_threshold: 64,
            fts_stale: false,
            document_count: 2,
            chunk_count: 1,
            node_count: 0,
            edge_count: 0,
            raw_count: 0,
            wiki_count: 1,
            index_entry_count: 0,
            index_coverage: 0.0,
            uncompiled_raw_count: 0,
            embedding_manifest_match: true,
            embed_provider: "mock".into(),
            embed_model: "mock".into(),
            wings: Vec::new(),
            embed_dims: dims,
            ready_for_search: true,
            ingest_roots_configured: false,
            pid: 0,
            uptime_seconds: 0,
            db_file_bytes: None,
            wal_bytes: 0,
            wal_warn_bytes: 0,
            auto_backup: None,
            db_path: store.path().display().to_string(),
        };
        let report = wake_up(&store, status.clone(), Some("alice"), 5, 20).expect("wake");
        assert_eq!(report.agent_name.as_deref(), Some("alice"));
        assert_eq!(report.diary.len(), 1);
        assert_eq!(report.diary[0].content, "session start notes");
        assert_eq!(report.pinned.len(), 1);
        assert_eq!(report.pinned[0].title, "Pinned page");
        assert!(report.schema.is_none());

        crate::wiki::update_schema(&store, "# conventions\n- be kind\n", None, None).unwrap();
        let report2 = wake_up(&store, status, Some("alice"), 5, 20).expect("wake2");
        assert!(report2.schema.is_some());
        assert!(report2.schema.as_ref().unwrap().content.contains("be kind"));
    }

    struct FailingEmbedder(usize);

    #[async_trait::async_trait]
    impl crate::embeddings::EmbeddingProvider for FailingEmbedder {
        async fn embed(&self, _: &[String]) -> crate::error::Result<Vec<Vec<f32>>> {
            Err(crate::error::AppError::embeddings(
                "simulated embed failure",
            ))
        }

        fn dimensions(&self) -> usize {
            self.0
        }
    }

    #[tokio::test]
    async fn diary_write_respects_mutation_guard_and_stays_atomic_on_embed_failure() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = crate::config::Config {
            db_path: dir.path().join("diary-atomic.lin"),
            embedding_dims: 8,
            ..crate::config::Config::for_tests()
        };
        let store = crate::testkit::open_test_store(&cfg.db_path).unwrap();

        let guard = store
            .corpus_lane()
            .try_corpus_mutation_guard("test lock")
            .unwrap();
        let mock: std::sync::Arc<dyn crate::embeddings::EmbeddingProvider> =
            std::sync::Arc::new(crate::embeddings::MockEmbedder::new(8));
        let err = super::diary_write(
            &store,
            &mock,
            &cfg,
            super::DiaryWriteCommand {
                agent_name: "alice".into(),
                content: "locked out".into(),
                topic: None,
                title: None,
                wing: None,
                log_ops: false,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, crate::error::AppError::Busy(_)), "{err}");
        drop(guard);

        let failing: std::sync::Arc<dyn crate::embeddings::EmbeddingProvider> =
            std::sync::Arc::new(FailingEmbedder(8));
        let err = super::diary_write(
            &store,
            &failing,
            &cfg,
            super::DiaryWriteCommand {
                agent_name: "alice".into(),
                content: "must not leave orphan document".into(),
                topic: None,
                title: None,
                wing: None,
                log_ops: false,
            },
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, crate::error::AppError::Embeddings(_)),
            "{err}"
        );
        assert!(store.documents().list_documents().unwrap().is_empty());
    }
}
