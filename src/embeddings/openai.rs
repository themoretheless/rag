//! OpenAI-compatible HTTP embedding provider.

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

use super::EmbeddingProvider;

/// TCP/TLS connect timeout for embedding requests.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// Whole-request timeout for one embedding batch.
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Maximum number of input strings per `/embeddings` request.
const MAX_BATCH_SIZE: usize = 64;

/// OpenAI-compatible embedder (`POST {base_url}/embeddings`).
#[derive(Debug, Clone)]
pub struct OpenAiEmbedder {
    client: Client,
    base_url: String,
    api_key: String,
    model: String,
    dims: usize,
}

impl OpenAiEmbedder {
    /// Build an embedder. `base_url` is the API root (e.g. `https://api.openai.com/v1`).
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        model: impl Into<String>,
        dims: usize,
    ) -> Result<Self> {
        if dims == 0 {
            return Err(AppError::embeddings(
                "embedding dimensions must be greater than zero",
            ));
        }
        let base_url = base_url.into().trim_end_matches('/').to_string();
        if base_url.is_empty() {
            return Err(AppError::embeddings("embedding base_url must not be empty"));
        }
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| AppError::embeddings(format!("failed to build HTTP client: {e}")))?;

        Ok(Self {
            client,
            base_url,
            api_key: api_key.into(),
            model: model.into(),
            dims,
        })
    }

    /// Configured vector dimensionality.
    pub fn dims(&self) -> usize {
        self.dims
    }

    /// Model name sent in the request body.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Base URL (without trailing slash).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn embeddings_url(&self) -> String {
        format!("{}/embeddings", self.base_url)
    }

    async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        debug_assert!(!texts.is_empty());
        debug_assert!(texts.len() <= MAX_BATCH_SIZE);

        let body = EmbeddingsRequest {
            model: &self.model,
            input: texts,
        };

        let mut req = self.client.post(self.embeddings_url()).json(&body);
        if !self.api_key.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }
        let response = req
            .send()
            .await
            .map_err(|e| AppError::embeddings(format!("embeddings request failed: {e}")))?;

        let status = response.status();
        if !status.is_success() {
            let status_code = status.as_u16();
            let body_text = super::error_body_excerpt(response).await;
            return Err(AppError::embeddings(format!(
                "embeddings API returned HTTP {status_code}: {body_text}"
            )));
        }

        let parsed: EmbeddingsResponse = response.json().await.map_err(|e| {
            AppError::embeddings(format!("failed to parse embeddings response: {e}"))
        })?;

        if parsed.data.len() != texts.len() {
            return Err(AppError::embeddings(format!(
                "embeddings API returned {} vectors for {} inputs",
                parsed.data.len(),
                texts.len()
            )));
        }

        validate_and_order_response(parsed, self.dims)
    }
}

#[async_trait]
impl EmbeddingProvider for OpenAiEmbedder {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }

        let mut all = Vec::with_capacity(texts.len());
        for batch in texts.chunks(MAX_BATCH_SIZE) {
            let vectors = self.embed_batch(batch).await?;
            all.extend(vectors);
        }
        Ok(all)
    }

    fn dimensions(&self) -> usize {
        self.dims
    }
}

#[derive(Debug, Serialize)]
struct EmbeddingsRequest<'a> {
    model: &'a str,
    input: &'a [String],
}

#[derive(Debug, Deserialize)]
struct EmbeddingsResponse {
    data: Vec<EmbeddingData>,
}

#[derive(Debug, Deserialize)]
struct EmbeddingData {
    embedding: Vec<f32>,
    #[serde(default)]
    index: Option<usize>,
}

fn validate_and_order_response(parsed: EmbeddingsResponse, dims: usize) -> Result<Vec<Vec<f32>>> {
    // Validate per-item `index`: either all items provide contiguous 0..N
    // indices (which we sort by), or none provide `index` and we keep wire order.
    let index_count = parsed
        .data
        .iter()
        .filter(|item| item.index.is_some())
        .count();
    let mut items = parsed.data;
    if index_count == items.len() {
        items.sort_by_key(|item| item.index);
        for (i, item) in items.iter().enumerate() {
            if item.index != Some(i) {
                return Err(AppError::embeddings(format!(
                    "embeddings API returned unexpected or duplicate index {:?} at position {i}",
                    item.index
                )));
            }
        }
    } else if index_count > 0 {
        return Err(AppError::embeddings(
            "embeddings API returned inconsistent item indices",
        ));
    }

    let mut vectors = Vec::with_capacity(items.len());
    for item in items {
        super::validate_embedding(&item.embedding, dims)?;
        vectors.push(item.embedding);
    }
    Ok(vectors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_response_index_validation_rejects_duplicate_and_partial_indices() {
        let dup: EmbeddingsResponse = serde_json::from_str(
            r#"{"data":[{"embedding":[1.0,0.0],"index":0},{"embedding":[0.0,1.0],"index":0}]}"#,
        )
        .unwrap();
        assert!(validate_and_order_response(dup, 2).is_err());

        let mixed: EmbeddingsResponse = serde_json::from_str(
            r#"{"data":[{"embedding":[1.0,0.0],"index":0},{"embedding":[0.0,1.0]}]}"#,
        )
        .unwrap();
        assert!(validate_and_order_response(mixed, 2).is_err());

        let reordered: EmbeddingsResponse = serde_json::from_str(
            r#"{"data":[{"embedding":[0.0,1.0],"index":1},{"embedding":[1.0,0.0],"index":0}]}"#,
        )
        .unwrap();
        let vecs = validate_and_order_response(reordered, 2).unwrap();
        assert_eq!(vecs, vec![vec![1.0, 0.0], vec![0.0, 1.0]]);

        let omitted: EmbeddingsResponse =
            serde_json::from_str(r#"{"data":[{"embedding":[0.0,1.0]},{"embedding":[1.0,0.0]}]}"#)
                .unwrap();
        let vecs = validate_and_order_response(omitted, 2).unwrap();
        assert_eq!(vecs, vec![vec![0.0, 1.0], vec![1.0, 0.0]]);
    }
}
