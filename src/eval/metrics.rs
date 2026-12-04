//! Pure retrieval scoring for title-labelled eval queries.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RankedTitle {
    pub rank: usize,
    pub document_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_uri: Option<String>,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScoredQuery {
    pub id: String,
    pub recall_at_k: f64,
    pub reciprocal_rank: f64,
    pub ndcg_at_k: f64,
    pub results: Vec<ScoredResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScoredResult {
    pub rank: usize,
    pub document_title: String,
    pub relevance: u32,
    pub score: f32,
}

/// Score ranked hits against graded `document_title → relevance` labels.
pub fn score_ranked_titles(
    query_id: &str,
    labels: &[(String, u32)],
    hits: &[RankedTitle],
    top_k: usize,
) -> ScoredQuery {
    let mut label_map: HashMap<&str, u32> = HashMap::new();
    for (title, relevance) in labels {
        label_map
            .entry(title.as_str())
            .and_modify(|existing| *existing = (*existing).max(*relevance))
            .or_insert(*relevance);
    }
    let mut seen = HashSet::new();
    let results: Vec<_> = hits
        .iter()
        .take(top_k)
        .map(|hit| {
            let stripped_uri = hit.document_uri.as_deref().and_then(|uri| {
                uri.strip_prefix("eval://")
                    .or_else(|| uri.strip_prefix("file://"))
            });
            let matched = hit
                .document_uri
                .as_deref()
                .into_iter()
                .chain(stripped_uri)
                .chain(std::iter::once(hit.document_title.as_str()))
                .find_map(|key| label_map.get(key).map(|&rel| (key, rel)));
            let dedupe_key = matched
                .map(|(k, _)| k)
                .or(hit.document_uri.as_deref())
                .unwrap_or(hit.document_title.as_str())
                .to_string();
            let relevance = if seen.insert(dedupe_key) {
                matched.map(|(_, rel)| rel).unwrap_or(0)
            } else {
                0
            };
            ScoredResult {
                rank: hit.rank,
                document_title: hit.document_title.clone(),
                relevance,
                score: hit.score,
            }
        })
        .collect();
    let reciprocal_rank = results
        .iter()
        .position(|h| h.relevance > 0)
        .map(|idx| 1.0 / (idx + 1) as f64)
        .unwrap_or(0.0);
    let dcg = gain(results.iter().map(|h| h.relevance));
    let mut ideal: Vec<u32> = label_map.values().copied().filter(|&r| r > 0).collect();
    let relevant_count = ideal.len();
    ideal.sort_unstable_by(|a, b| b.cmp(a));
    ideal.truncate(top_k);
    let idcg = gain(ideal.into_iter());
    let recall_at_k = if relevant_count == 0 {
        0.0
    } else {
        results.iter().filter(|h| h.relevance > 0).count() as f64 / relevant_count as f64
    };
    ScoredQuery {
        id: query_id.to_string(),
        recall_at_k,
        reciprocal_rank,
        ndcg_at_k: if idcg == 0.0 { 0.0 } else { dcg / idcg },
        results,
    }
}

fn gain(values: impl Iterator<Item = u32>) -> f64 {
    values
        .enumerate()
        .map(|(i, r)| {
            let capped = r.min(30) as i32;
            (2_f64.powi(capped) - 1.0) / ((i + 2) as f64).log2()
        })
        .sum()
}

/// Mean of the values, or 0 when empty.
/// Recall and reciprocal rank of `ranked` hits against `expected` documents.
///
/// Each side is `(document_id, uri)`; a hit matches an expected document when
/// either the id or the uri is equal (blank values never match).
pub fn recall_and_mrr(expected: &[(&str, &str)], ranked: &[(&str, &str)]) -> (f64, f64) {
    let matches = |hit: &(&str, &str), want: &(&str, &str)| {
        (!want.0.is_empty() && hit.0 == want.0) || (!want.1.is_empty() && hit.1 == want.1)
    };
    let found = expected
        .iter()
        .filter(|want| ranked.iter().any(|hit| matches(hit, want)))
        .count();
    let rank = ranked
        .iter()
        .position(|hit| expected.iter().any(|want| matches(hit, want)));
    let recall = found as f64 / expected.len().max(1) as f64;
    let mrr = rank.map(|r| 1.0 / (r + 1) as f64).unwrap_or(0.0);
    (recall, mrr)
}

pub fn macro_average(values: impl Iterator<Item = f64>) -> f64 {
    let mut sum = 0.0;
    let mut n = 0usize;
    for value in values {
        sum += value;
        n += 1;
    }
    if n == 0 { 0.0 } else { sum / n as f64 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perfect_hit_scores_one() {
        let scored = score_ranked_titles(
            "q1",
            &[("a.md".into(), 3)],
            &[RankedTitle {
                rank: 1,
                document_title: "a.md".into(),
                document_uri: None,
                score: 1.0,
            }],
            5,
        );
        assert_eq!(scored.recall_at_k, 1.0);
        assert_eq!(scored.reciprocal_rank, 1.0);
        assert!(scored.ndcg_at_k > 0.99);
    }

    #[test]
    fn zero_relevance_duplicate_labels_and_large_grades_stay_bounded() {
        let labels = vec![
            ("a.md".into(), 2),
            ("a.md".into(), 100),   // duplicate takes max (100), capped in gain
            ("noise.md".into(), 0), // zero relevance must not dilute recall
        ];
        let hits = vec![RankedTitle {
            rank: 0, // ignored in favor of 1-based slice position
            document_title: "a.md".into(),
            document_uri: None,
            score: 1.0,
        }];
        let scored = score_ranked_titles("q2", &labels, &hits, 5);
        assert_eq!(scored.recall_at_k, 1.0);
        assert_eq!(scored.reciprocal_rank, 1.0);
        assert!(scored.ndcg_at_k.is_finite() && (scored.ndcg_at_k - 1.0).abs() < 1e-9);
    }

    #[test]
    fn uri_and_path_labels_disambiguate_same_basename_documents() {
        let labels = vec![("src/a/mod.rs".into(), 3), ("src/b/mod.rs".into(), 2)];
        let hits = vec![
            RankedTitle {
                rank: 1,
                document_title: "mod.rs".into(),
                document_uri: Some("eval://src/a/mod.rs".into()),
                score: 0.9,
            },
            RankedTitle {
                rank: 2,
                document_title: "mod.rs".into(),
                document_uri: Some("eval://src/b/mod.rs".into()),
                score: 0.8,
            },
        ];
        let scored = score_ranked_titles("q-paths", &labels, &hits, 5);
        assert_eq!(scored.recall_at_k, 1.0);
        assert_eq!(scored.results[0].relevance, 3);
        assert_eq!(scored.results[1].relevance, 2);
    }
}
