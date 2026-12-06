//! Offline and gateway evaluation primitives: immutable dataset identity,
//! search setting profiles, A/B compare, checkpoints, and error labels.

mod answer_judge;
mod apply;
mod checkpoint;
mod compare;
mod export;
mod judges;
mod labels;
mod metrics;
mod prompts;
mod settings;
mod trace;
mod triad;

pub use answer_judge::{
    AnswerJudgeInput, AnswerJudgeResult, AnswerJudgeScores, LlmJudgeScores, PromptRef,
    judge_answer_heuristic, judge_answer_llm, merge_llm_scores, parse_llm_judge_json,
};
pub use apply::apply_settings_profile;
pub use checkpoint::{Checkpoint, load_checkpoint, save_checkpoint};
pub use compare::{CompareReport, QuerySideMetrics, RegressionEntry, compare_query_metrics};
pub use export::{
    EXPORT_BUNDLE_VERSION, EvalExportBundle, ReplayReport, load_export_bundle, replay_bundle,
    replay_run_payload,
};
pub use judges::{CitationJudgeInput, CitationJudgeResult, judge_citations};
pub use labels::{ErrorLabel, QueryErrorLabel};
pub use metrics::{RankedTitle, ScoredQuery, macro_average, recall_and_mrr, score_ranked_titles};
pub use prompts::{
    ANSWER_JUDGE_V1_BODY, ANSWER_JUDGE_V1_NAME, ANSWER_JUDGE_V1_VERSION, PROMPT_KIND_ANSWER_JUDGE,
    PromptVersion, builtin_answer_judge, prompt_content_hash, validate_prompt,
};
pub use settings::SearchSettingsProfile;
pub use trace::{RetrievalTrace, SourceVersion, SpanBuilder, TraceSpan, source_versions_json};
pub use triad::{TriadModeInput, TriadModeMetrics, TriadReport, mapping_notes, triad_report};

use crate::util::content_hash;
use std::path::Path;

/// Content-addressed identity of a dataset file (immutable version marker).
pub fn dataset_content_hash(path: &Path) -> crate::error::Result<String> {
    let raw = std::fs::read(path).map_err(|e| {
        crate::error::AppError::config(format!("read dataset {}: {e}", path.display()))
    })?;
    Ok(content_hash(&String::from_utf8_lossy(&raw)))
}

/// Hash arbitrary UTF-8 bytes (for in-memory or already-loaded datasets).
pub fn dataset_bytes_hash(raw: &str) -> String {
    content_hash(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dataset_bytes_hash_is_stable_and_content_sensitive() {
        let raw = "{\"query\":\"a\"}\n{\"query\":\"b\"}\n";
        assert_eq!(dataset_bytes_hash(raw), dataset_bytes_hash(raw));
        assert_eq!(dataset_bytes_hash(raw), content_hash(raw));
        assert_ne!(
            dataset_bytes_hash(raw),
            dataset_bytes_hash(&raw.replace('b', "c"))
        );
        assert_ne!(dataset_bytes_hash(""), dataset_bytes_hash(" "));
    }

    #[test]
    fn dataset_bytes_hash_matches_the_file_hash_of_the_same_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dataset.jsonl");
        let raw = "{\"query\":\"wiki\"}\n";
        std::fs::write(&path, raw).unwrap();
        assert_eq!(
            dataset_content_hash(&path).unwrap(),
            dataset_bytes_hash(raw)
        );
        assert!(dataset_content_hash(&dir.path().join("missing.jsonl")).is_err());
    }

    #[test]
    fn committed_ab_compare_artifacts_match_the_current_dataset() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let current = dataset_content_hash(&root.join("data/eval/repository-v1.json")).unwrap();
        for name in [
            "repository-v1.rerank-mock-compare.json",
            "repository-v1.rewrite-mock-compare.json",
        ] {
            let raw = std::fs::read_to_string(root.join("data/eval").join(name)).unwrap();
            let report: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(
                report["dataset_content_hash"].as_str().unwrap(),
                current,
                "{name} was measured on another dataset version; re-measure with eval --settings-a/--settings-b --compare-out"
            );
        }
    }
}
