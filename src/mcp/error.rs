//! Map domain errors onto JSON-RPC error data for MCP clients.
//!
//! Mirrors `http_api::error` for the other transport: the wire code comes from
//! [`AppError::code`], only the JSON-RPC classification is decided here.

use rmcp::ErrorData as McpError;

use crate::error::AppError;

/// Map an [`AppError`] to MCP error data. A function rather than a `From`
/// impl: both types are foreign to this crate since the store split.
///
/// Every error carries `data.code` from [`AppError::code`], so agents can
/// tell a CAS `CONFLICT` from `INVALID_REQUEST` even though both use the
/// JSON-RPC `invalid_params` class. Failures that are not the caller's
/// (`Busy`, `Timeout`, `Embeddings`, `Llm`, the store) use `internal_error`,
/// the class HTTP answers with a 5xx; the retryable ones carry retry hints.
pub fn mcp_error(err: AppError) -> McpError {
    let code = err.code();
    let data = Some(serde_json::json!({ "code": code }));
    match err {
        AppError::NotFound(msg) => McpError::resource_not_found(msg, data),
        AppError::Config(msg)
        | AppError::Invalid(msg)
        | AppError::Chunking(msg)
        | AppError::Conflict(msg)
        | AppError::Forbidden(msg) => McpError::invalid_params(msg, data),
        AppError::Busy(msg) | AppError::Timeout(msg) => McpError::internal_error(
            msg,
            Some(serde_json::json!({
                "code": code,
                "retryable": true,
                "retry_after_ms": 1_000,
            })),
        ),
        AppError::Llm(msg) | AppError::Embeddings(msg) => McpError::internal_error(msg, data),
        other => McpError::internal_error(other.to_string(), data),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::ErrorCode;

    #[test]
    fn config_maps_to_invalid_params_and_busy_carries_retry_data() {
        let invalid = mcp_error(AppError::config("bad"));
        assert_eq!(invalid.code, ErrorCode::INVALID_PARAMS);
        let timeout = mcp_error(AppError::timeout("budget"));
        assert_eq!(timeout.code, ErrorCode::INTERNAL_ERROR);
        let data = timeout.data.expect("timeout data");
        assert_eq!(data["code"], "TIMEOUT");
        assert_eq!(data["retryable"], true);
        for (upstream, code) in [
            (AppError::embeddings("x"), "EMBEDDINGS_ERROR"),
            (AppError::llm("x"), "LLM_ERROR"),
        ] {
            let error = mcp_error(upstream);
            assert_eq!(error.code, ErrorCode::INTERNAL_ERROR);
            assert_eq!(error.data.expect("upstream data")["code"], code);
        }
        let missing = mcp_error(AppError::not_found("gone"));
        assert_eq!(missing.code, ErrorCode::RESOURCE_NOT_FOUND);
        let busy = mcp_error(AppError::busy("lane"));
        assert_eq!(busy.code, ErrorCode::INTERNAL_ERROR);
        let data = busy.data.expect("busy carries retry data");
        assert_eq!(data["code"], "STORE_BUSY");
        assert_eq!(data["retryable"], true);
    }

    #[test]
    fn conflict_and_invalid_input_are_distinguishable_by_data_code() {
        let conflict = mcp_error(AppError::conflict("stale revision"));
        let invalid = mcp_error(AppError::config("slug required"));
        assert_eq!(conflict.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(invalid.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(conflict.data.unwrap()["code"], "CONFLICT");
        assert_eq!(invalid.data.unwrap()["code"], "INVALID_REQUEST");
    }
}
