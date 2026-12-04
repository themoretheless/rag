//! Versioned retrieval evaluation for the existing lex / vec / hybrid paths.

use anyhow::{Context, Result, bail};
use rag_mcp::db::search::SearchQuery;
use rag_mcp::embeddings::EmbeddingProvider;
use rag_mcp::eval::{
    Checkpoint, QueryErrorLabel, QuerySideMetrics, SearchSettingsProfile, TriadModeInput,
    apply_settings_profile, compare_query_metrics, dataset_content_hash, load_checkpoint,
    load_export_bundle, replay_bundle, save_checkpoint, triad_report,
};
use rag_mcp::models::{SearchHit, SearchMode};
use rag_mcp::wiki;
use rag_mcp::{Config, Store};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

const VERSION: u32 = 1;
const DEFAULT_DATASET: &str = "data/eval/example-v1.json";
// Retained in the JSON report as a historical scale marker, never as an ANN trigger.
const CHUNK_OBSERVATION_MARKER: u64 = 50_000;
const ANN_P95_MS: f64 = 300.0;
const SYNTHETIC_CHUNKS_PER_DOCUMENT: usize = 256;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dataset {
    version: u32,
    name: String,
    corpus: Vec<String>,
    queries: Vec<LabeledQuery>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LabeledQuery {
    id: String,
    query: String,
    relevant: Vec<Label>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Label {
    document_title: String,
    relevance: u32,
}

#[derive(Serialize)]
struct Report {
    dataset_version: u32,
    dataset_name: String,
    dataset_content_hash: String,
    top_k: usize,
    corpus: CorpusDiagnostics,
    sampling: SamplingDiagnostics,
    resources: ResourceDiagnostics,
    modes: Vec<ModeReport>,
    scale_recommendation: Recommendation,
}
#[derive(Serialize)]
struct CorpusDiagnostics {
    documents: u64,
    chunks: u64,
    ingest_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    synthetic: Option<SyntheticDiagnostics>,
}
#[derive(Serialize)]
struct SyntheticDiagnostics {
    requested_chunks: usize,
    generated_documents: usize,
}
#[derive(Serialize)]
struct SamplingDiagnostics {
    queries: usize,
    warmup: usize,
    repeat: usize,
    samples_per_mode: usize,
}
#[derive(Serialize)]
struct ResourceDiagnostics {
    #[serde(skip_serializing_if = "Option::is_none")]
    rss_mib: Option<f64>,
}
#[derive(Serialize)]
struct ModeReport {
    mode: String,
    recall_at_k: f64,
    mrr: f64,
    ndcg_at_k: f64,
    mean_search_ms: f64,
    p95_search_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    search_throughput_qps: Option<f64>,
    queries: Vec<QueryReport>,
}
#[derive(Serialize)]
struct QueryReport {
    id: String,
    recall_at_k: f64,
    reciprocal_rank: f64,
    ndcg_at_k: f64,
    embedding_ms: f64,
    search_ms: f64,
    results: Vec<ResultItem>,
}
#[derive(Serialize)]
struct ResultItem {
    rank: usize,
    document_title: String,
    relevance: u32,
    score: f32,
}
#[derive(Serialize)]
struct Recommendation {
    path: String,
    reason: String,
    /// Historical report field retained for JSON compatibility; observation only.
    chunk_threshold: u64,
    p95_search_ms_threshold: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    rss_mib_threshold: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    throughput_qps_threshold: Option<f64>,
    failed_thresholds: Vec<String>,
}

#[derive(Clone, Copy)]
struct RecommendationThresholds {
    p95_search_ms: f64,
    rss_mib: Option<f64>,
    throughput_qps: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SyntheticDocument {
    title: String,
    uri: String,
    content: String,
}

struct Args {
    root: PathBuf,
    dataset: PathBuf,
    top_k: usize,
    modes: Vec<SearchMode>,
    json: bool,
    min_recall_at_k: Option<f64>,
    min_mrr: Option<f64>,
    max_p95_ms: Option<f64>,
    max_rss_mib: Option<f64>,
    min_throughput_qps: Option<f64>,
    feedback_jsonl: Option<PathBuf>,
    history_jsonl: Option<PathBuf>,
    warmup: usize,
    repeat: usize,
    synthetic_chunks: Option<usize>,
    settings_a: Option<PathBuf>,
    settings_b: Option<PathBuf>,
    compare_out: Option<PathBuf>,
    checkpoint: Option<PathBuf>,
    error_labels: Option<PathBuf>,
    replay: Option<PathBuf>,
    triad_out: Option<PathBuf>,
}

fn main() -> Result<()> {
    rag_mcp::bootstrap::init_tracing("warn");
    let args = parse_args()?;
    tokio::runtime::Runtime::new()?.block_on(run(args))
}

/// Retrieval eval on a throwaway database. --golden remains a --dataset alias.
/// A/B compare: both --settings-a and --settings-b; resume via --checkpoint.
/// --replay recomputes heuristic judges from an export bundle (no live search).
/// --triad-out writes a RAG-triad-named JSON report (unmeasured metrics null).
#[derive(clap::Parser)]
#[command(name = "eval")]
struct Cli {
    #[arg(long, value_name = "DIR", default_value = ".")]
    root: PathBuf,
    #[arg(long, value_name = "FILE.json", alias = "golden")]
    dataset: Option<PathBuf>,
    #[arg(long, value_name = "N", default_value_t = 5)]
    top_k: usize,
    /// Comma-separated search modes (lex,vec,hybrid).
    #[arg(long, value_name = "CSV")]
    modes: Option<String>,
    #[arg(long)]
    json: bool,
    #[arg(long, value_name = "N")]
    min_recall_at_k: Option<f64>,
    #[arg(long, value_name = "N")]
    min_mrr: Option<f64>,
    #[arg(long, value_name = "N")]
    max_p95_ms: Option<f64>,
    #[arg(long, value_name = "N")]
    max_rss_mib: Option<f64>,
    #[arg(long, value_name = "N")]
    min_throughput_qps: Option<f64>,
    #[arg(long, value_name = "FILE")]
    feedback_jsonl: Option<PathBuf>,
    #[arg(long, value_name = "FILE")]
    history_jsonl: Option<PathBuf>,
    #[arg(long, value_name = "N", default_value_t = 0)]
    warmup: usize,
    #[arg(long, value_name = "N", default_value_t = 1)]
    repeat: usize,
    #[arg(long, value_name = "N")]
    synthetic_chunks: Option<usize>,
    #[arg(long, value_name = "FILE.json")]
    settings_a: Option<PathBuf>,
    #[arg(long, value_name = "FILE.json")]
    settings_b: Option<PathBuf>,
    #[arg(long, value_name = "FILE.json")]
    compare_out: Option<PathBuf>,
    #[arg(long, value_name = "FILE.json")]
    checkpoint: Option<PathBuf>,
    #[arg(long, value_name = "FILE.jsonl")]
    error_labels: Option<PathBuf>,
    #[arg(long, value_name = "FILE.json")]
    replay: Option<PathBuf>,
    #[arg(long, value_name = "FILE.json")]
    triad_out: Option<PathBuf>,
}

fn parse_args() -> Result<Args> {
    validate_args(<Cli as clap::Parser>::parse())
}

#[cfg(test)]
fn parse_args_from<I, S>(args: I) -> Result<Args>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let argv = std::iter::once("eval".to_string()).chain(args.into_iter().map(Into::into));
    validate_args(<Cli as clap::Parser>::try_parse_from(argv)?)
}

fn validate_args(cli: Cli) -> Result<Args> {
    let Cli {
        root,
        dataset,
        top_k,
        modes,
        json,
        min_recall_at_k,
        min_mrr,
        max_p95_ms,
        max_rss_mib,
        min_throughput_qps,
        feedback_jsonl,
        history_jsonl,
        warmup,
        repeat,
        synthetic_chunks,
        settings_a,
        settings_b,
        compare_out,
        checkpoint,
        error_labels,
        replay,
        triad_out,
    } = cli;
    let modes = match modes {
        Some(csv) => csv
            .split(',')
            .map(|m| SearchMode::parse(m.trim()))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(anyhow::Error::msg)?,
        None => vec![SearchMode::Lex, SearchMode::Vec, SearchMode::Hybrid],
    };
    if top_k == 0 {
        bail!("--top-k must be greater than zero");
    }
    if repeat == 0 {
        bail!("--repeat must be greater than zero");
    }
    if synthetic_chunks == Some(0) {
        bail!("--synthetic-chunks must be greater than zero");
    }
    let root = root.canonicalize().unwrap_or(root);
    for (name, value) in [("min-recall-at-k", min_recall_at_k), ("min-mrr", min_mrr)] {
        if value.is_some_and(|v| !(0.0..=1.0).contains(&v)) {
            bail!("--{name} must be between 0 and 1");
        }
    }
    if max_p95_ms.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        bail!("--max-p95-ms must be greater than zero");
    }
    if max_rss_mib.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        bail!("--max-rss-mib must be greater than zero");
    }
    if min_throughput_qps.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        bail!("--min-throughput-qps must be greater than zero");
    }
    let compare = settings_a.is_some() || settings_b.is_some();
    if compare && (settings_a.is_none() || settings_b.is_none()) {
        bail!("A/B compare requires both --settings-a and --settings-b");
    }
    if checkpoint.is_some() && !compare {
        bail!("--checkpoint requires --settings-a and --settings-b");
    }
    if error_labels.is_some() && !compare {
        bail!("--error-labels requires --settings-a and --settings-b");
    }
    if replay.is_some() && compare {
        bail!("--replay cannot be combined with A/B compare");
    }
    Ok(Args {
        dataset: dataset.unwrap_or_else(|| root.join(DEFAULT_DATASET)),
        root,
        top_k,
        modes,
        json,
        min_recall_at_k,
        min_mrr,
        max_p95_ms,
        max_rss_mib,
        min_throughput_qps,
        feedback_jsonl,
        history_jsonl,
        warmup,
        repeat,
        synthetic_chunks,
        settings_a,
        settings_b,
        compare_out,
        checkpoint,
        error_labels,
        replay,
        triad_out,
    })
}

async fn run(args: Args) -> Result<()> {
    if let Some(path) = &args.replay {
        let bundle = load_export_bundle(path).map_err(|e| anyhow::anyhow!(e))?;
        let report = replay_bundle(&bundle).map_err(|e| anyhow::anyhow!(e))?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    let dataset = load_dataset(&args.dataset)?;
    let dataset_hash = dataset_content_hash(&args.dataset).map_err(|e| anyhow::anyhow!(e))?;
    let _tmp_dir = tempfile::Builder::new()
        .prefix("rag-eval-")
        .tempdir()
        .context("create temporary eval database directory")?;
    let db_path = _tmp_dir.path().join("eval.lin");
    if args.settings_a.is_some() {
        let report = evaluate_compare(&args, dataset, &dataset_hash, &db_path).await?;
        if let Some(path) = &args.compare_out {
            std::fs::write(path, serde_json::to_string_pretty(&report)?)
                .with_context(|| format!("write compare report {}", path.display()))?;
        }
        if args.json || args.compare_out.is_none() {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            eprintln!(
                "compare {} vs {}: {} regressions, {} improvements (hash {})",
                report.side_a_name,
                report.side_b_name,
                report.regressions.len(),
                report.improvements.len(),
                report.dataset_content_hash
            );
        }
        if !report.regressions.is_empty()
            && (args.min_recall_at_k.is_some() || args.min_mrr.is_some())
        {
            bail!(
                "A/B compare found {} metric regressions; see compare report",
                report.regressions.len()
            );
        }
        return Ok(());
    }
    let report = evaluate(&args, dataset, &dataset_hash, &db_path).await?;
    if let Some(path) = &args.triad_out {
        write_triad_report(path, &report)?;
    }
    if let Some(path) = &args.feedback_jsonl {
        append_feedback(path, &report)?;
    }
    if let Some(path) = &args.history_jsonl {
        append_jsonl(path, &report)?;
    }
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_report(&report);
    }
    for mode in &report.modes {
        if args
            .min_recall_at_k
            .is_some_and(|min| mode.recall_at_k < min)
        {
            bail!(
                "{} recall@{} {:.4} is below threshold {:.4}",
                mode.mode,
                args.top_k,
                mode.recall_at_k,
                args.min_recall_at_k.unwrap()
            );
        }
        if args.min_mrr.is_some_and(|min| mode.mrr < min) {
            bail!(
                "{} MRR {:.4} is below threshold {:.4}",
                mode.mode,
                mode.mrr,
                args.min_mrr.unwrap()
            );
        }
        if args.max_p95_ms.is_some_and(|max| mode.p95_search_ms > max) {
            bail!(
                "{} p95 {:.2}ms exceeds threshold {:.2}ms",
                mode.mode,
                mode.p95_search_ms,
                args.max_p95_ms.unwrap()
            );
        }
        if mode.mode != "lex" {
            if let Some(minimum) = args.min_throughput_qps {
                let measured = mode.search_throughput_qps.with_context(|| {
                    format!("{} search throughput could not be measured", mode.mode)
                })?;
                if measured < minimum {
                    bail!(
                        "{} throughput {:.2} qps is below threshold {:.2} qps",
                        mode.mode,
                        measured,
                        minimum
                    );
                }
            }
        }
    }
    if let Some(maximum) = args.max_rss_mib {
        let measured = report
            .resources
            .rss_mib
            .context("RSS could not be measured on this platform; cannot enforce --max-rss-mib")?;
        if measured > maximum {
            bail!(
                "RSS {:.2} MiB exceeds threshold {:.2} MiB",
                measured,
                maximum
            );
        }
    }
    Ok(())
}

fn append_jsonl(path: &Path, value: &impl Serialize) -> Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("open JSONL output {}", path.display()))?;
    serde_json::to_writer(&mut file, value)?;
    file.write_all(b"\n")?;
    Ok(())
}

fn append_feedback(path: &Path, report: &Report) -> Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("open feedback output {}", path.display()))?;
    for mode in &report.modes {
        for query in &mode.queries {
            serde_json::to_writer(
                &mut file,
                &serde_json::json!({
                    "dataset": report.dataset_name, "mode": mode.mode, "top_k": report.top_k,
                    "query_id": query.id, "recall_at_k": query.recall_at_k,
                    "reciprocal_rank": query.reciprocal_rank, "ndcg_at_k": query.ndcg_at_k,
                    "results": query.results,
                }),
            )?;
            file.write_all(b"\n")?;
        }
    }
    Ok(())
}

fn generate_synthetic_documents(
    requested_chunks: usize,
    chunk_size: usize,
    chunk_overlap: usize,
) -> Result<Vec<SyntheticDocument>> {
    if requested_chunks == 0 {
        return Ok(Vec::new());
    }
    if chunk_size == 0 || chunk_overlap >= chunk_size {
        bail!("synthetic generation needs chunk_size > 0 and chunk_overlap < chunk_size");
    }
    let step = chunk_size - chunk_overlap;
    let mut remaining = requested_chunks;
    let mut documents = Vec::new();
    while remaining > 0 {
        let document_index = documents.len();
        let document_chunks = remaining.min(SYNTHETIC_CHUNKS_PER_DOCUMENT);
        let content_len = (document_chunks - 1)
            .checked_mul(step)
            .and_then(|tail| chunk_size.checked_add(tail))
            .context("synthetic corpus size overflows usize")?;
        let title = format!("synthetic-{document_index:06}.txt");
        documents.push(SyntheticDocument {
            uri: format!("eval://synthetic/{title}"),
            title,
            content: synthetic_content(document_index, content_len),
        });
        remaining -= document_chunks;
    }
    Ok(documents)
}

fn synthetic_content(document_index: usize, len: usize) -> String {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64 ^ document_index as u64;
    let mut content = String::with_capacity(len);
    for _ in 0..len {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        content.push(char::from(b'a' + (state % 26) as u8));
    }
    content
}

/// Write the RAG-triad-named view of a finished retrieval report.
/// Only measured signals map; the rest are null (see docs/RETRIEVAL_EVALUATION.md).
fn write_triad_report(path: &Path, report: &Report) -> Result<()> {
    let modes = report
        .modes
        .iter()
        .map(|mode| TriadModeInput {
            mode: mode.mode.clone(),
            recall_at_k: mode.recall_at_k,
            // Retrieval-only eval: no answer judge ran, so faithfulness is null.
            faithfulness: None,
        })
        .collect();
    let triad = triad_report(
        &report.dataset_name,
        &report.dataset_content_hash,
        report.top_k,
        modes,
    );
    let json = serde_json::to_string_pretty(&triad)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, json)?;
    eprintln!("triad report written to {}", path.display());
    Ok(())
}

async fn evaluate(
    args: &Args,
    dataset: Dataset,
    dataset_hash: &str,
    db_path: &Path,
) -> Result<Report> {
    let rag_mcp::bootstrap::OfflineRuntime {
        config,
        store,
        embedder,
    } = rag_mcp::bootstrap::open_offline(db_path.to_path_buf())?;
    let started = Instant::now();
    for relative in &dataset.corpus {
        let path = args.root.join(relative);
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("non-UTF-8 corpus filename")?
            .to_string();
        wiki::ingest_raw(
            &store,
            &embedder,
            &config,
            wiki::RawIngest {
                text,
                title: Some(title),
                uri: Some(format!("eval://{relative}")),
                wing: None,
                room: None,
                source_file: Some(path.display().to_string()),
            },
        )
        .await
        .with_context(|| format!("ingest {relative}"))?;
    }
    let synthetic = if let Some(requested_chunks) = args.synthetic_chunks {
        let chunks_before = store.maintenance().stats()?.1;
        let documents = generate_synthetic_documents(
            requested_chunks,
            config.chunk_size,
            config.chunk_overlap,
        )?;
        let generated_documents = documents.len();
        for document in documents {
            wiki::ingest_raw(
                &store,
                &embedder,
                &config,
                wiki::RawIngest {
                    text: document.content,
                    title: Some(document.title),
                    uri: Some(document.uri),
                    wing: None,
                    room: None,
                    source_file: None,
                },
            )
            .await
            .context("ingest deterministic synthetic corpus")?;
        }
        let chunks_after = store.maintenance().stats()?.1;
        let generated_chunks = chunks_after
            .checked_sub(chunks_before)
            .context("synthetic ingest reduced the chunk count")?;
        if generated_chunks != requested_chunks as u64 {
            bail!(
                "synthetic generator requested {requested_chunks} chunks but ingest produced \
                 {generated_chunks}; check chunking configuration"
            );
        }
        Some(SyntheticDiagnostics {
            requested_chunks,
            generated_documents,
        })
    } else {
        None
    };
    let ingest_ms = ms(started);
    let (documents, chunks, _, _) = store.maintenance().stats()?;
    let samples_per_mode = dataset
        .queries
        .len()
        .checked_mul(args.repeat)
        .context("query count multiplied by --repeat overflows usize")?;
    let eval_context = EvalModeContext {
        store: &store,
        embedder: &embedder,
        config: &config,
        queries: &dataset.queries,
        top_k: args.top_k,
    };
    let mut modes = Vec::new();
    for mode in &args.modes {
        modes.push(eval_mode(&eval_context, *mode, args.warmup, args.repeat).await?);
    }
    let worst_p95 = modes
        .iter()
        .filter(|m| m.mode != "lex")
        .map(|m| m.p95_search_ms)
        .reduce(f64::max);
    let minimum_throughput_qps = modes
        .iter()
        .filter(|m| m.mode != "lex")
        .filter_map(|m| m.search_throughput_qps)
        .reduce(f64::min);
    let rss_mib = process_rss_mib();
    let thresholds = RecommendationThresholds {
        p95_search_ms: args.max_p95_ms.unwrap_or(ANN_P95_MS),
        rss_mib: args.max_rss_mib,
        throughput_qps: args.min_throughput_qps,
    };
    Ok(Report {
        dataset_version: dataset.version,
        dataset_name: dataset.name,
        dataset_content_hash: dataset_hash.to_string(),
        top_k: args.top_k,
        corpus: CorpusDiagnostics {
            documents,
            chunks,
            ingest_ms,
            synthetic,
        },
        sampling: SamplingDiagnostics {
            queries: dataset.queries.len(),
            warmup: args.warmup,
            repeat: args.repeat,
            samples_per_mode,
        },
        resources: ResourceDiagnostics { rss_mib },
        modes,
        scale_recommendation: recommend(
            chunks,
            worst_p95,
            rss_mib,
            minimum_throughput_qps,
            thresholds,
        ),
    })
}

async fn evaluate_compare(
    args: &Args,
    dataset: Dataset,
    dataset_hash: &str,
    db_path: &Path,
) -> Result<rag_mcp::eval::CompareReport> {
    let settings_a =
        SearchSettingsProfile::load(args.settings_a.as_ref().context("missing --settings-a")?)
            .map_err(|e| anyhow::anyhow!(e))?;
    let settings_b =
        SearchSettingsProfile::load(args.settings_b.as_ref().context("missing --settings-b")?)
            .map_err(|e| anyhow::anyhow!(e))?;
    let side_a_name = settings_a.display_name("A");
    let side_b_name = settings_b.display_name("B");
    let labels_by_id: HashMap<String, _> = if let Some(path) = &args.error_labels {
        QueryErrorLabel::load_jsonl(path)
            .map_err(|e| anyhow::anyhow!(e))?
            .into_iter()
            .map(|item| (item.query_id, item.label))
            .collect()
    } else {
        HashMap::new()
    };

    let mut checkpoint = if let Some(path) = &args.checkpoint {
        match load_checkpoint(path).map_err(|e| anyhow::anyhow!(e))? {
            Some(existing)
                if existing.compatible_with(dataset_hash, &side_a_name, &side_b_name) =>
            {
                existing
            }
            Some(_) => bail!(
                "checkpoint {} does not match dataset/settings; delete it or pass a new path",
                path.display()
            ),
            None => Checkpoint {
                dataset_content_hash: dataset_hash.to_string(),
                settings_a_name: side_a_name.clone(),
                settings_b_name: side_b_name.clone(),
                ..Default::default()
            },
        }
    } else {
        Checkpoint {
            dataset_content_hash: dataset_hash.to_string(),
            settings_a_name: side_a_name.clone(),
            settings_b_name: side_b_name.clone(),
            ..Default::default()
        }
    };

    let rag_mcp::bootstrap::OfflineRuntime {
        config,
        store,
        embedder,
    } = rag_mcp::bootstrap::open_offline(db_path.to_path_buf())?;
    for relative in &dataset.corpus {
        let path = args.root.join(relative);
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("non-UTF-8 corpus filename")?
            .to_string();
        wiki::ingest_raw(
            &store,
            &embedder,
            &config,
            wiki::RawIngest {
                text,
                title: Some(title),
                uri: Some(format!("eval://{relative}")),
                wing: None,
                room: None,
                source_file: Some(path.display().to_string()),
            },
        )
        .await
        .with_context(|| format!("ingest {relative}"))?;
    }

    for query in &dataset.queries {
        if checkpoint.completed_query_ids.contains(&query.id) {
            continue;
        }
        let a =
            eval_query_with_settings(&store, &embedder, &config, query, &settings_a, args.top_k)
                .await?;
        let b =
            eval_query_with_settings(&store, &embedder, &config, query, &settings_b, args.top_k)
                .await?;
        checkpoint.record(
            query.id.clone(),
            QuerySideMetrics {
                recall_at_k: a.recall_at_k,
                reciprocal_rank: a.reciprocal_rank,
                ndcg_at_k: a.ndcg_at_k,
            },
            QuerySideMetrics {
                recall_at_k: b.recall_at_k,
                reciprocal_rank: b.reciprocal_rank,
                ndcg_at_k: b.ndcg_at_k,
            },
            labels_by_id.get(&query.id).cloned(),
        );
        if let Some(path) = &args.checkpoint {
            save_checkpoint(path, &checkpoint).map_err(|e| anyhow::anyhow!(e))?;
        }
    }

    let pairs = checkpoint
        .pairs
        .into_iter()
        .map(|pair| {
            let label = pair
                .error_label
                .or_else(|| labels_by_id.get(&pair.query_id).cloned());
            (pair.query_id, pair.side_a, pair.side_b, label)
        })
        .collect();
    Ok(compare_query_metrics(
        dataset_hash.to_string(),
        settings_a,
        settings_b,
        pairs,
        1e-9,
    ))
}

/// Deterministic stub variants for `rewrite = "mock"` settings profiles.
///
/// Mirrors the shape of LLM rewrites (alternative phrasings) without any live
/// LLM: suffix-padded paraphrase stand-ins that keep the original terms so
/// lexical matching still works. Used to validate the rewrite → per-variant
/// search → RRF fusion plumbing offline.
fn mock_rewrite_variants(query: &str) -> Vec<String> {
    let q = query.trim();
    vec![
        format!("{q} overview"),
        format!("{q} explained"),
        format!("{q} documentation"),
    ]
}

struct MockRewriteCompleter;

#[async_trait::async_trait]
impl rag_mcp::llm::ChatCompleter for MockRewriteCompleter {
    fn model(&self) -> &str {
        "eval/mock-rewrite"
    }

    async fn complete(
        &self,
        messages: &[rag_mcp::llm::ChatMessage],
    ) -> rag_mcp::error::Result<String> {
        let user = messages
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .map(|m| m.content.as_str())
            .unwrap_or_default();
        let query = user.rsplit("Query:").next().unwrap_or(user).trim();
        Ok(mock_rewrite_variants(query).join("\n"))
    }

    async fn complete_with_max_tokens(
        &self,
        messages: &[rag_mcp::llm::ChatMessage],
        _max_tokens: u32,
    ) -> rag_mcp::error::Result<String> {
        self.complete(messages).await
    }
}

async fn eval_query_with_settings(
    store: &Store,
    embedder: &Arc<dyn EmbeddingProvider>,
    config: &Config,
    query: &LabeledQuery,
    profile: &SearchSettingsProfile,
    default_top_k: usize,
) -> Result<QueryReport> {
    let validated =
        apply_settings_profile(SearchQuery::default(), profile).map_err(anyhow::Error::msg)?;
    let mode = if profile.mode.is_some() {
        validated.mode
    } else {
        SearchMode::Lex
    };
    let top_k = profile.top_k.unwrap_or(default_top_k);
    let rewrite_mock = profile
        .rewrite
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|kind| {
            if kind.eq_ignore_ascii_case("mock") {
                Ok(())
            } else {
                Err(anyhow::anyhow!(
                    "settings rewrite '{kind}' unsupported in eval CLI: only 'mock' is available offline"
                ))
            }
        })
        .transpose()?
        .is_some();
    let rerank_mock = profile
        .rerank
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|kind| {
            if kind.eq_ignore_ascii_case("mock") {
                Ok(())
            } else {
                Err(anyhow::anyhow!(
                    "settings rerank '{kind}' unsupported in eval CLI: only 'mock' is available offline"
                ))
            }
        })
        .transpose()?
        .is_some();
    let mut eval_config = config.clone();
    if rerank_mock {
        // Mirror production: expand the candidate pool to at least 50 before reranking.
        eval_config.rerank_top_n = eval_config.rerank_top_n.max(50);
    }
    let command = rag_mcp::retrieval::SearchRequest {
        query: query.query.clone(),
        mode: Some(mode.as_str().into()),
        top_k: Some(top_k),
        wing: profile.wing.clone(),
        room: profile.room.clone(),
        layer: profile.layer.clone(),
        min_score: profile.min_score,
        diversity: profile.diversity.clone(),
        max_chunks_per_document: profile.max_chunks_per_document,
        rrf_k: profile.rrf_k,
        recency_half_life_days: profile.recency_half_life_days,
        rewrite: rewrite_mock.then_some(true),
        rerank: rerank_mock.then_some(true),
        timeout_ms: Some(30_000),
        ..Default::default()
    }
    .into_command(&eval_config);

    let mock_llm = MockRewriteCompleter;
    let transform_llm: Option<&dyn rag_mcp::llm::ChatCompleter> =
        rewrite_mock.then_some(&mock_llm as &dyn rag_mcp::llm::ChatCompleter);
    let reranker_override = rerank_mock.then(|| {
        Arc::new(rag_mcp::rerank::MockReranker) as Arc<dyn rag_mcp::rerank::RerankProvider>
    });
    let started = Instant::now();
    let hits = rag_mcp::retrieval::execute_search_with_llm_and_reranker(
        store,
        embedder.as_ref(),
        &eval_config,
        command,
        transform_llm,
        reranker_override,
    )
    .await?;
    let total_ms = ms(started);
    let embedding_ms = hits
        .first()
        .and_then(|hit| hit.explanation.as_ref())
        .and_then(|explanation| explanation.embed_ms)
        .unwrap_or(0.0)
        .min(total_ms);
    let search_ms = (total_ms - embedding_ms).max(0.0);
    Ok(score(query, hits, embedding_ms, search_ms, top_k))
}

fn load_dataset(path: &Path) -> Result<Dataset> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read dataset {}", path.display()))?;
    let data: Dataset =
        serde_json::from_str(&raw).with_context(|| format!("parse dataset {}", path.display()))?;
    if data.version != VERSION {
        bail!(
            "unsupported dataset version {}; expected {VERSION}",
            data.version
        );
    }
    if data.corpus.is_empty() || data.queries.is_empty() {
        bail!("dataset corpus and queries must not be empty");
    }
    let rel_paths: HashSet<&str> = data.corpus.iter().map(String::as_str).collect();
    if rel_paths.len() != data.corpus.len() {
        bail!("corpus paths must be unique");
    }
    let eval_uris: HashSet<String> = data.corpus.iter().map(|p| format!("eval://{p}")).collect();
    let mut basename_counts: HashMap<&str, usize> = HashMap::new();
    for path in &data.corpus {
        if let Some(name) = Path::new(path).file_name().and_then(|n| n.to_str()) {
            *basename_counts.entry(name).or_insert(0) += 1;
        }
    }
    let mut query_ids = HashSet::new();
    for q in &data.queries {
        if !query_ids.insert(q.id.as_str()) {
            bail!("duplicate query id '{}'", q.id);
        }
        for label in &q.relevant {
            let key = label.document_title.as_str();
            if rel_paths.contains(key) || eval_uris.contains(key) {
                continue;
            }
            match basename_counts.get(key).copied().unwrap_or(0) {
                1 => {}
                0 => bail!("query '{}' references a document outside the corpus", q.id),
                _ => bail!(
                    "query '{}' label '{}' matches multiple corpus files; use the relative corpus path or eval:// URI",
                    q.id,
                    label.document_title
                ),
            }
        }
        if q.id.trim().is_empty() || q.query.trim().is_empty() || q.relevant.is_empty() {
            bail!("each query needs a non-empty id, query, and relevant labels");
        }
        if q.relevant.iter().any(|l| l.relevance == 0) {
            bail!(
                "query '{}' contains relevance 0; omit non-relevant documents",
                q.id
            );
        }
        let unique: HashSet<_> = q.relevant.iter().map(|l| &l.document_title).collect();
        if unique.len() != q.relevant.len() {
            bail!("query '{}' contains duplicate document labels", q.id);
        }
    }
    Ok(data)
}

struct EvalModeContext<'a> {
    store: &'a Store,
    embedder: &'a Arc<dyn EmbeddingProvider>,
    config: &'a Config,
    queries: &'a [LabeledQuery],
    top_k: usize,
}

async fn eval_mode(
    context: &EvalModeContext<'_>,
    mode: SearchMode,
    warmup: usize,
    repeat: usize,
) -> Result<ModeReport> {
    for _ in 0..warmup {
        for query in context.queries {
            let _ = eval_query(
                context.store,
                context.embedder,
                context.config,
                query,
                mode,
                context.top_k,
            )
            .await?;
        }
    }

    let mut reports = Vec::with_capacity(context.queries.len());
    let mut embedding_totals = vec![0.0; context.queries.len()];
    let mut search_totals = vec![0.0; context.queries.len()];
    let mut timings = Vec::with_capacity(context.queries.len() * repeat);
    for repetition in 0..repeat {
        for (query_index, query) in context.queries.iter().enumerate() {
            let report = eval_query(
                context.store,
                context.embedder,
                context.config,
                query,
                mode,
                context.top_k,
            )
            .await?;
            embedding_totals[query_index] += report.embedding_ms;
            search_totals[query_index] += report.search_ms;
            timings.push(report.search_ms);
            if repetition == 0 {
                reports.push(report);
            }
        }
    }
    for (query_index, report) in reports.iter_mut().enumerate() {
        report.embedding_ms = embedding_totals[query_index] / repeat as f64;
        report.search_ms = search_totals[query_index] / repeat as f64;
    }
    let n = reports.len() as f64;
    timings.sort_by(f64::total_cmp);
    let sample_count = timings.len() as f64;
    let total_search_ms = timings.iter().sum::<f64>();
    Ok(ModeReport {
        mode: mode.as_str().into(),
        recall_at_k: reports.iter().map(|q| q.recall_at_k).sum::<f64>() / n,
        mrr: reports.iter().map(|q| q.reciprocal_rank).sum::<f64>() / n,
        ndcg_at_k: reports.iter().map(|q| q.ndcg_at_k).sum::<f64>() / n,
        mean_search_ms: total_search_ms / sample_count,
        p95_search_ms: percentile(&timings),
        search_throughput_qps: measured_throughput_qps(timings.len(), total_search_ms),
        queries: reports,
    })
}

/// Deadline for one evaluated search. Scale runs measure latency instead of
/// failing on the 5 s request default.
const EVAL_SEARCH_TIMEOUT_MS: u64 = 600_000;

async fn eval_query(
    store: &Store,
    embedder: &Arc<dyn EmbeddingProvider>,
    config: &Config,
    query: &LabeledQuery,
    mode: SearchMode,
    top_k: usize,
) -> Result<QueryReport> {
    // The path a `search` call takes in production: request defaults from the
    // config (per-document cap, token budget), embedding, corpus guard, fusion.
    let command = rag_mcp::retrieval::SearchRequest {
        query: query.query.clone(),
        mode: Some(mode.as_str().into()),
        top_k: Some(top_k),
        timeout_ms: Some(EVAL_SEARCH_TIMEOUT_MS),
        ..Default::default()
    }
    .into_command(config);
    let started = Instant::now();
    let hits =
        rag_mcp::retrieval::execute_search(store, embedder.as_ref(), config, command).await?;
    let total_ms = ms(started);
    let embedding_ms = hits
        .first()
        .and_then(|hit| hit.explanation.as_ref())
        .and_then(|explanation| explanation.embed_ms)
        .unwrap_or(0.0)
        .min(total_ms);
    Ok(score(
        query,
        hits,
        embedding_ms,
        total_ms - embedding_ms,
        top_k,
    ))
}

fn score(
    query: &LabeledQuery,
    hits: Vec<SearchHit>,
    embedding_ms: f64,
    search_ms: f64,
    top_k: usize,
) -> QueryReport {
    let labels: Vec<(String, u32)> = query
        .relevant
        .iter()
        .map(|l| (l.document_title.clone(), l.relevance))
        .collect();
    let ranked: Vec<rag_mcp::eval::RankedTitle> = hits
        .into_iter()
        .take(top_k)
        .enumerate()
        .map(|(i, h)| rag_mcp::eval::RankedTitle {
            rank: i + 1,
            document_title: h.document_title,
            document_uri: Some(h.document_uri),
            score: h.score,
        })
        .collect();
    let scored = rag_mcp::eval::score_ranked_titles(&query.id, &labels, &ranked, top_k);
    QueryReport {
        id: scored.id,
        recall_at_k: scored.recall_at_k,
        reciprocal_rank: scored.reciprocal_rank,
        ndcg_at_k: scored.ndcg_at_k,
        embedding_ms,
        search_ms,
        results: scored
            .results
            .into_iter()
            .map(|r| ResultItem {
                rank: r.rank,
                document_title: r.document_title,
                relevance: r.relevance,
                score: r.score,
            })
            .collect(),
    }
}
fn percentile(sorted: &[f64]) -> f64 {
    sorted[((sorted.len() - 1) as f64 * 0.95).ceil() as usize]
}
fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1_000.0
}

fn measured_throughput_qps(samples: usize, total_search_ms: f64) -> Option<f64> {
    if samples > 0 && total_search_ms.is_finite() && total_search_ms > 0.0 {
        Some(samples as f64 * 1_000.0 / total_search_ms)
    } else {
        None
    }
}

#[cfg(any(target_os = "linux", test))]
fn linux_rss_mib(status: &str) -> Option<f64> {
    ["VmHWM:", "VmRSS:"].into_iter().find_map(|field| {
        status
            .lines()
            .find(|line| line.starts_with(field))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse::<f64>().ok())
            .map(|kib| kib / 1_024.0)
    })
}

fn process_rss_mib() -> Option<f64> {
    #[cfg(target_os = "linux")]
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(rss_mib) = linux_rss_mib(&status) {
            return Some(rss_mib);
        }
    }

    #[cfg(unix)]
    {
        let pid = std::process::id().to_string();
        let output = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", pid.as_str()])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8(output.stdout)
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()
            .map(|kib| kib / 1_024.0)
    }

    #[cfg(not(unix))]
    {
        None
    }
}

fn recommend(
    chunks: u64,
    p95_search_ms: Option<f64>,
    rss_mib: Option<f64>,
    throughput_qps: Option<f64>,
    thresholds: RecommendationThresholds,
) -> Recommendation {
    let vector_path_measured = p95_search_ms.is_some();
    let mut failed_thresholds = Vec::new();
    if p95_search_ms.is_some_and(|measured| measured > thresholds.p95_search_ms) {
        failed_thresholds.push("p95_search_ms".to_string());
    }
    if vector_path_measured
        && thresholds
            .rss_mib
            .zip(rss_mib)
            .is_some_and(|(maximum, measured)| measured > maximum)
    {
        failed_thresholds.push("rss_mib".to_string());
    }
    if thresholds
        .throughput_qps
        .zip(throughput_qps)
        .is_some_and(|(minimum, measured)| measured < minimum)
    {
        failed_thresholds.push("throughput_qps".to_string());
    }

    let mut observations = vec![format!(
        "{chunks} chunks observed (chunk count is not an ANN trigger)"
    )];
    match p95_search_ms {
        Some(measured) => observations.push(format!(
            "vector/hybrid p95 {measured:.2} ms against {:.2} ms",
            thresholds.p95_search_ms
        )),
        None => observations.push("vector/hybrid latency not measured".into()),
    }
    match (rss_mib, thresholds.rss_mib) {
        (Some(measured), Some(maximum)) => {
            observations.push(format!("RSS {measured:.2} MiB against {maximum:.2} MiB"))
        }
        (Some(measured), None) => observations.push(format!(
            "RSS {measured:.2} MiB observed without a configured threshold"
        )),
        (None, Some(_)) => observations.push("RSS unavailable; threshold not evaluated".into()),
        (None, None) => observations.push("RSS unavailable".into()),
    }
    match (throughput_qps, thresholds.throughput_qps) {
        (Some(measured), Some(minimum)) => observations.push(format!(
            "vector/hybrid throughput {measured:.2} qps against {minimum:.2} qps"
        )),
        (Some(measured), None) => observations.push(format!(
            "vector/hybrid throughput {measured:.2} qps observed without a configured threshold"
        )),
        (None, Some(_)) => observations
            .push("vector/hybrid throughput unavailable; threshold not evaluated".into()),
        (None, None) => observations.push("vector/hybrid throughput not measured".into()),
    }
    if failed_thresholds.is_empty() {
        observations.push("no measured ANN threshold failed".into());
    } else {
        observations.push(format!(
            "failed measured threshold(s): {}",
            failed_thresholds.join(", ")
        ));
    }

    Recommendation {
        path: if failed_thresholds.is_empty() {
            "full_scan"
        } else {
            "investigate_future_ann"
        }
        .into(),
        reason: observations.join("; "),
        chunk_threshold: CHUNK_OBSERVATION_MARKER,
        p95_search_ms_threshold: thresholds.p95_search_ms,
        rss_mib_threshold: thresholds.rss_mib,
        throughput_qps_threshold: thresholds.throughput_qps,
        failed_thresholds,
    }
}

fn print_report(r: &Report) {
    println!(
        "dataset={} version={} hash={} top_k={} corpus={} docs/{} chunks ingest={:.2}ms",
        r.dataset_name,
        r.dataset_version,
        r.dataset_content_hash,
        r.top_k,
        r.corpus.documents,
        r.corpus.chunks,
        r.corpus.ingest_ms
    );
    if let Some(synthetic) = &r.corpus.synthetic {
        println!(
            "synthetic={} chunks/{} documents",
            synthetic.requested_chunks, synthetic.generated_documents
        );
    }
    println!(
        "sampling={} measured/mode ({} queries x repeat {}), warmup={} pass(es)",
        r.sampling.samples_per_mode, r.sampling.queries, r.sampling.repeat, r.sampling.warmup
    );
    if let Some(rss_mib) = r.resources.rss_mib {
        println!("rss={rss_mib:.2}MiB");
    } else {
        println!("rss=unavailable");
    }
    for mode in &r.modes {
        let throughput = mode
            .search_throughput_qps
            .map(|qps| format!("{qps:.2}"))
            .unwrap_or_else(|| "unavailable".into());
        println!(
            "\n{} recall@{}={:.3} MRR={:.3} nDCG@{}={:.3} search_mean={:.2}ms search_p95={:.2}ms search_qps={}",
            mode.mode,
            r.top_k,
            mode.recall_at_k,
            mode.mrr,
            r.top_k,
            mode.ndcg_at_k,
            mode.mean_search_ms,
            mode.p95_search_ms,
            throughput
        );
        for q in &mode.queries {
            println!(
                "  {} recall={:.3} rr={:.3} ndcg={:.3} embed={:.2}ms search={:.2}ms",
                q.id, q.recall_at_k, q.reciprocal_rank, q.ndcg_at_k, q.embedding_ms, q.search_ms
            );
            for h in &q.results {
                println!(
                    "    {:>2}. rel={} score={:.4} {}",
                    h.rank, h.relevance, h.score, h.document_title
                );
            }
        }
    }
    println!(
        "\nscale={} — {}",
        r.scale_recommendation.path, r.scale_recommendation.reason
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use rag_mcp::chunking::{Chunker, from_config};

    #[test]
    fn dataset_labels_must_reference_unique_corpus_filenames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dataset.json");
        for (corpus, title) in [
            (vec!["a.md"], "missing.md"),
            (vec!["x/a.md", "y/a.md"], "a.md"),
        ] {
            std::fs::write(&path, serde_json::json!({"version":1,"name":"invalid","corpus":corpus,
                "queries":[{"id":"q","query":"question","relevant":[{"document_title":title,"relevance":3}]}]}).to_string()).unwrap();
            assert!(load_dataset(&path).is_err());
        }
    }

    #[test]
    fn parse_args_keeps_sampling_defaults_backward_compatible() {
        let args = parse_args_from(std::iter::empty::<&str>()).unwrap();

        assert_eq!(args.warmup, 0);
        assert_eq!(args.repeat, 1);
        assert_eq!(args.synthetic_chunks, None);
        assert_eq!(args.max_rss_mib, None);
        assert_eq!(args.min_throughput_qps, None);
        assert_eq!(args.top_k, 5);
        assert_eq!(args.modes.len(), 3);
        assert_eq!(args.replay, None);
    }

    #[test]
    fn parse_args_accepts_sampling_and_synthetic_options() {
        let args = parse_args_from([
            "--warmup",
            "2",
            "--repeat",
            "7",
            "--synthetic-chunks",
            "1000",
            "--max-rss-mib",
            "2048",
            "--min-throughput-qps",
            "5",
            "--modes",
            "vec",
        ])
        .unwrap();

        assert_eq!(args.warmup, 2);
        assert_eq!(args.repeat, 7);
        assert_eq!(args.synthetic_chunks, Some(1000));
        assert_eq!(args.max_rss_mib, Some(2048.0));
        assert_eq!(args.min_throughput_qps, Some(5.0));
        assert_eq!(args.modes.len(), 1);
        assert_eq!(args.modes[0], SearchMode::Vec);
    }

    #[test]
    fn parse_args_rejects_invalid_sampling_and_resource_thresholds() {
        let repeat_error = parse_args_from(["--repeat", "0"])
            .err()
            .unwrap()
            .to_string();
        let synthetic_error = parse_args_from(["--synthetic-chunks", "0"])
            .err()
            .unwrap()
            .to_string();
        let rss_error = parse_args_from(["--max-rss-mib", "0"])
            .err()
            .unwrap()
            .to_string();
        let throughput_error = parse_args_from(["--min-throughput-qps", "NaN"])
            .err()
            .unwrap()
            .to_string();

        assert!(repeat_error.contains("--repeat must be greater than zero"));
        assert!(synthetic_error.contains("--synthetic-chunks must be greater than zero"));
        assert!(rss_error.contains("--max-rss-mib must be greater than zero"));
        assert!(throughput_error.contains("--min-throughput-qps must be greater than zero"));
    }

    #[test]
    fn percentile_uses_the_nearest_rank_ceiling() {
        assert_eq!(percentile(&[7.0]), 7.0);
        assert_eq!(percentile(&[1.0, 2.0]), 2.0);
        let twenty: Vec<_> = (1..=20).map(f64::from).collect();
        assert_eq!(percentile(&twenty), 20.0);
    }

    #[test]
    fn synthetic_generation_is_deterministic_and_exact() {
        let first = generate_synthetic_documents(513, 16, 4).unwrap();
        let second = generate_synthetic_documents(513, 16, 4).unwrap();
        let chunker = from_config(16, 4);
        let actual_chunks: usize = first
            .iter()
            .map(|document| Chunker::chunk(&chunker, &document.content).len())
            .sum();

        assert_eq!(first, second);
        assert_eq!(first.len(), 3);
        assert_eq!(actual_chunks, 513);
        assert_eq!(first[0].title, "synthetic-000000.txt");
        assert!(
            first
                .iter()
                .all(|document| !document.content.chars().any(char::is_whitespace))
        );
    }

    #[test]
    fn measured_scale_results_keep_full_scan_beyond_chunk_marker() {
        let thresholds = RecommendationThresholds {
            p95_search_ms: 300.0,
            rss_mib: None,
            throughput_qps: None,
        };

        for (chunks, p95_search_ms) in [(10_111, 48.83), (100_111, 133.98)] {
            let recommendation = recommend(
                chunks,
                Some(p95_search_ms),
                Some(512.0),
                Some(1_000.0 / p95_search_ms),
                thresholds,
            );

            assert_eq!(recommendation.path, "full_scan");
            assert!(recommendation.failed_thresholds.is_empty());
            assert!(recommendation.reason.contains("not an ANN trigger"));
        }
    }

    #[test]
    fn ann_requires_a_measured_threshold_failure() {
        let thresholds = RecommendationThresholds {
            p95_search_ms: 300.0,
            rss_mib: Some(2_048.0),
            throughput_qps: Some(5.0),
        };
        let unmeasured = recommend(1_000_000, None, None, None, thresholds);
        assert_eq!(unmeasured.path, "full_scan");
        assert!(unmeasured.failed_thresholds.is_empty());

        let failed = recommend(1_000, Some(301.0), Some(2_049.0), Some(4.0), thresholds);
        assert_eq!(failed.path, "investigate_future_ann");
        assert_eq!(
            failed.failed_thresholds,
            ["p95_search_ms", "rss_mib", "throughput_qps"]
        );
    }

    #[test]
    fn throughput_and_linux_rss_observations_are_calculated() {
        assert_eq!(measured_throughput_qps(5, 250.0), Some(20.0));
        assert_eq!(measured_throughput_qps(0, 250.0), None);
        assert_eq!(measured_throughput_qps(5, 0.0), None);
        assert_eq!(
            linux_rss_mib("Name:\teval\nVmRSS:\t1024 kB\nVmHWM:\t2048 kB\n"),
            Some(2.0)
        );
    }

    #[test]
    fn duplicate_basenames_validate_by_path_and_reject_ambiguous_bare_titles() {
        let dir = tempfile::tempdir().unwrap();
        let make_json = |label: &str| {
            serde_json::json!({
                "version": 1,
                "name": "dup-names",
                "corpus": ["src/a/mod.rs", "src/b/mod.rs"],
                "queries": [{
                    "id": "q1",
                    "query": "alpha",
                    "relevant": [{ "document_title": label, "relevance": 3 }]
                }]
            })
            .to_string()
        };
        let valid_path = dir.path().join("valid.json");
        std::fs::write(&valid_path, make_json("src/b/mod.rs")).unwrap();
        assert!(load_dataset(&valid_path).is_ok());

        let ambig_path = dir.path().join("ambig.json");
        std::fs::write(&ambig_path, make_json("mod.rs")).unwrap();
        let err = load_dataset(&ambig_path).err().unwrap().to_string();
        assert!(err.contains("matches multiple corpus files"), "{err}");
    }

    #[tokio::test]
    async fn settings_profile_runs_through_production_retrieval_with_mocks() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = rag_mcp::bootstrap::open_offline(dir.path().join("eval-settings.lin"))
            .expect("open offline");
        for (idx, body) in [
            "Harbor tides peak twice daily in coastal charts.",
            "Sourdough rye fermentation schedules need hydration tracking.",
        ]
        .iter()
        .enumerate()
        {
            wiki::ingest_raw(
                &runtime.store,
                &runtime.embedder,
                &runtime.config,
                wiki::RawIngest {
                    text: (*body).into(),
                    title: Some(format!("doc-{idx}.md")),
                    uri: Some(format!("eval://docs/doc-{idx}.md")),
                    wing: None,
                    room: None,
                    source_file: None,
                },
            )
            .await
            .unwrap();
        }
        let query = LabeledQuery {
            id: "q-harbor".into(),
            query: "harbor tides".into(),
            relevant: vec![Label {
                document_title: "docs/doc-0.md".into(),
                relevance: 3,
            }],
        };
        let profile = SearchSettingsProfile {
            mode: Some("hybrid".into()),
            top_k: Some(5),
            rewrite: Some("mock".into()),
            rerank: Some("mock".into()),
            ..Default::default()
        };
        let report = eval_query_with_settings(
            &runtime.store,
            &runtime.embedder,
            &runtime.config,
            &query,
            &profile,
            5,
        )
        .await
        .unwrap();
        assert_eq!(report.recall_at_k, 1.0);
        assert_eq!(report.reciprocal_rank, 1.0);
    }
}
