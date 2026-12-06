//! Read-only captured source and code graph navigation over the shared store.
use super::{
    HttpState,
    error::{api_err, api_ok},
};
use crate::code_index::{
    CodeIndex, CodeQuery, CodeReadQuery, GitImpactQuery, PathQuery, RepoMapQuery,
};
use axum::{
    Router,
    extract::{Query, State},
    response::Response,
    routing::get,
};
use serde::{Deserialize, de::DeserializeOwned};
use std::collections::HashMap;

pub(super) fn routes() -> Router<HttpState> {
    Router::new()
        .route("/v1/code/map", get(map))
        .route("/v1/code/source", get(source))
        .route("/v1/code/impact", get(impact))
        .route("/v1/code/path", get(path))
        .route("/v1/code/changes", get(changes))
}
// URL values are strings. Deserialize flattened native queries through typed
// JSON scalars so numeric/bool selection fields retain their native contract.
fn parse_query<T: DeserializeOwned>(values: HashMap<String, String>) -> Result<T, crate::AppError> {
    let mut object = serde_json::Map::new();
    for (key, value) in values {
        let parsed = if matches!(
            key.as_str(),
            "limit"
                | "depth"
                | "budget_chars"
                | "budget_tokens"
                | "max_depth"
                | "max_work"
                | "max_paths"
                | "max_chars"
                | "start"
                | "end"
                | "start_byte"
                | "end_byte"
                | "max_files"
                | "max_bytes"
                | "max_affected"
                | "max_seeds"
                | "max_tests"
                | "test_max_work"
                | "dead_code_max_candidates"
                | "dead_code_max_documents"
                | "dead_code_max_bytes"
        ) {
            serde_json::Value::from(value.parse::<u64>().map_err(|_| {
                crate::AppError::config(format!("{key} must be a nonnegative integer"))
            })?)
        } else if matches!(
            key.as_str(),
            "include_ambiguous" | "include_containers" | "include_tests"
        ) {
            serde_json::Value::from(
                value
                    .parse::<bool>()
                    .map_err(|_| crate::AppError::config(format!("{key} must be true or false")))?,
            )
        } else {
            serde_json::Value::String(value)
        };
        object.insert(key, parsed);
    }
    serde_json::from_value(serde_json::Value::Object(object))
        .map_err(|error| crate::AppError::config(error.to_string()))
}
async fn map(
    State(state): State<HttpState>,
    Query(values): Query<HashMap<String, String>>,
) -> Response {
    let query: RepoMapQuery = match parse_query(values) {
        Ok(query) => query,
        Err(error) => return api_err(error),
    };
    match state
        .blocking("code_map", move |store| {
            Ok(CodeIndex::new(store)
                .code_snapshot_in_project(query.project.as_deref())?
                .repo_map(&query))
        })
        .await
    {
        Ok(value) => api_ok(value),
        Err(error) => api_err(error),
    }
}
async fn source(
    State(state): State<HttpState>,
    Query(values): Query<HashMap<String, String>>,
) -> Response {
    let query: CodeReadQuery = match parse_query(values) {
        Ok(query) => query,
        Err(error) => return api_err(error),
    };
    match state
        .blocking("code_source", move |store| {
            CodeIndex::new(store).code_read(&query)
        })
        .await
    {
        Ok(value) => api_ok(value),
        Err(error) => api_err(error),
    }
}
#[derive(Deserialize)]
struct ImpactQuery {
    project: Option<String>,
    #[serde(flatten)]
    selection: CodeQuery,
}
async fn impact(
    State(state): State<HttpState>,
    Query(values): Query<HashMap<String, String>>,
) -> Response {
    let mut query: ImpactQuery = match parse_query(values) {
        Ok(query) => query,
        Err(error) => return api_err(error),
    };
    if query.project.is_some()
        && query.selection.impact_project.is_some()
        && query.project != query.selection.impact_project
    {
        return api_err(crate::AppError::config(
            "project and impact_project disagree",
        ));
    }
    if query.project.is_some() {
        query.selection.impact_project = query.project;
    }
    match state.blocking("code_impact", move |store| {
        let snapshot = CodeIndex::new(store).code_snapshot_in_project(query.selection.impact_project.as_deref())?;
        let mut result = snapshot.query("impact", &query.selection);
        if let Some(error) = result["error"].as_str() { return Err(crate::AppError::config(error)); }
        if let Some(items) = result["items"].as_array_mut() {
            for item in items {
                if let Some(symbol) = item["symbol_id"].as_str().and_then(|id| snapshot.symbols.iter().find(|s| s.id == id)) {
                    item["symbol"] = serde_json::json!({"id":symbol.id,"name":symbol.name,"qualified_name":symbol.qualified_name,"path":symbol.path,"start_line":symbol.start_line,"end_line":symbol.end_line,"kind":symbol.kind});
                }
            }
        }
        Ok(result)
    }).await { Ok(value) => api_ok(value), Err(error) => api_err(error) }
}
async fn path(
    State(state): State<HttpState>,
    Query(values): Query<HashMap<String, String>>,
) -> Response {
    let query: PathQuery = match parse_query(values) {
        Ok(query) => query,
        Err(error) => return api_err(error),
    };
    match state
        .blocking("code_path", move |store| {
            Ok(CodeIndex::new(store)
                .code_snapshot_in_project(query.project.as_deref())?
                .trace_path(&query))
        })
        .await
    {
        Ok(value) => api_ok(value),
        Err(error) => api_err(error),
    }
}

async fn changes(
    State(state): State<HttpState>,
    Query(values): Query<HashMap<String, String>>,
) -> Response {
    let query: GitImpactQuery = match parse_query(values) {
        Ok(query) => query,
        Err(error) => return api_err(error),
    };
    let roots = state.config.ingest_roots.clone();
    match state
        .blocking("code_changes", move |_store| {
            crate::util::check_path_allowlist(std::path::Path::new(&query.repository), &roots)
                .map_err(|error| crate::error::AppError::Forbidden(error.to_string()))?;
            crate::code_index::git_diff_impact(&query, &roots)
        })
        .await
    {
        Ok(value) => api_ok(value),
        Err(error) => api_err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use std::sync::Arc;
    use tower::ServiceExt;

    #[tokio::test]
    async fn code_navigation_reads_indexed_project_and_excludes_other_projects_and_stale_source() {
        let directory = tempfile::tempdir().unwrap();
        let config = crate::config::Config {
            db_path: directory.path().join("code.lin"),
            ..Default::default()
        };
        let store = Arc::new(crate::testkit::open_test_store(&config.db_path).unwrap());
        for (id, project, content) in [
            ("one", "demo", "pub fn start(){leaf();}\nfn leaf(){}"),
            ("two", "other", "pub fn foreign(){}"),
        ] {
            store
                .upsert_document(&crate::models::Document {
                    id: id.into(),
                    uri: format!("file:///{id}.rs"),
                    source_file: Some(format!("/{id}.rs")),
                    content: content.into(),
                    wing: Some(project.into()),
                    ..Default::default()
                })
                .unwrap();
        }
        CodeIndex::new(&store).index_code().unwrap();
        let state = HttpState::from_context(
            crate::context::AppContext {
                store: store.clone(),
                config: Arc::new(config.clone()),
                embedder: crate::embeddings::build_provider(&config).unwrap(),
                llm: None,
            },
            false,
        );
        let app = super::super::api_router(state);
        async fn read(app: &Router, url: &str) -> (StatusCode, serde_json::Value) {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(url).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
            (status, serde_json::from_slice(&bytes).unwrap())
        }
        let (status, map) = read(&app, "/v1/code/map?project=demo&limit=80").await;
        assert_eq!(status, StatusCode::OK);
        assert!(map["map"].as_str().unwrap().contains("start"));
        assert!(!map.to_string().contains("foreign"));
        let (status, graph) = read(&app, "/v1/code/map?project=demo&view=subsystems&limit=80&max_work=20000&include_ambiguous=false").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(graph["view"], "subsystems");
        assert_eq!(graph["nodes"].as_array().unwrap().len(), 2);
        assert_eq!(graph["edges"].as_array().unwrap().len(), 1);
        assert!(!graph.to_string().contains("foreign"));
        let (status, _) = read(&app, "/v1/code/map?limit=invalid").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, source) = read(
            &app,
            "/v1/code/source?project=demo&symbol=leaf&max_chars=1000",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(source["code"].as_str().unwrap().contains("fn leaf"));
        assert_eq!(source["filesystem_read"], false);
        let (_, impact) = read(
            &app,
            "/v1/code/impact?project=demo&symbol=leaf&depth=5&limit=100",
        )
        .await;
        assert_eq!(impact["matched_symbols"], 1);
        assert!(impact.to_string().contains("start"));
        assert_eq!(impact["runtime_impact_proven"], false);
        let (_, path) = read(&app, "/v1/code/path?project=demo&from=start&to=leaf").await;
        assert_eq!(path["paths"].as_array().unwrap().len(), 1);
        assert_eq!(path["runtime_path_proven"], false);
        let (status, _) = read(&app, "/v1/code/source?project=demo&symbol=leaf&source=disk").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = read(
            &app,
            "/v1/code/impact?project=demo&impact_project=other&symbol=leaf",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        store
            .upsert_document(&crate::models::Document {
                id: "one".into(),
                uri: "file:///one.rs".into(),
                source_file: Some("/one.rs".into()),
                content: "pub fn changed(){}".into(),
                wing: Some("demo".into()),
                ..Default::default()
            })
            .unwrap();
        let (_, path) = read(&app, "/v1/code/path?project=demo&from=start&to=leaf").await;
        assert!(path["paths"].as_array().unwrap().is_empty());
        assert!(path["stale_documents_total"].as_u64().unwrap() > 0);
    }
    #[test]
    fn parse_query_keeps_dead_code_budget_fields_numeric() {
        let values: HashMap<String, String> = [
            ("project", "demo"),
            ("dead_code_max_candidates", "100"),
            ("dead_code_max_documents", "2000"),
            ("dead_code_max_bytes", "8388608"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let map: RepoMapQuery = parse_query(values.clone()).unwrap();
        assert_eq!(map.selection.dead_code_max_candidates, Some(100));
        assert_eq!(map.selection.dead_code_max_documents, Some(2000));
        assert_eq!(map.selection.dead_code_max_bytes, Some(8_388_608));
        let impact: ImpactQuery = parse_query(values.clone()).unwrap();
        assert_eq!(impact.selection.dead_code_max_candidates, Some(100));
        let mut bad = values;
        bad.insert("dead_code_max_candidates".into(), "lots".into());
        assert!(parse_query::<RepoMapQuery>(bad).is_err());
    }

    #[tokio::test]
    async fn git_investigation_requires_allowlisted_repository_and_returns_two_sided_tests() {
        use std::process::Command;
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path().join("repo");
        std::fs::create_dir_all(repository.join("src")).unwrap();
        let run = |args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(&repository)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "-q"]);
        std::fs::write(
            repository.join("Cargo.toml"),
            "[package]\nname='http-changes'\nversion='0.1.0'\nedition='2021'\n",
        )
        .unwrap();
        let before = "pub fn price()->i32{1}\npub fn entry()->i32{price()}\n#[test]fn smoke(){let _=entry();}\n";
        let after = "pub fn price()->i64{2}\npub fn entry()->i64{price()}\n#[test]fn smoke(){let _=entry();}\n";
        std::fs::write(repository.join("src/lib.rs"), before).unwrap();
        run(&["add", "."]);
        run(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=",
            "commit",
            "-qm",
            "base",
        ]);
        std::fs::write(repository.join("src/lib.rs"), after).unwrap();
        let config = crate::config::Config {
            db_path: directory.path().join("store.lin"),
            ingest_roots: vec![repository.clone()],
            ..Default::default()
        };
        let store = Arc::new(crate::testkit::open_test_store(&config.db_path).unwrap());
        let app = super::super::api_router(HttpState::from_context(
            crate::context::AppContext {
                store,
                config: Arc::new(config.clone()),
                embedder: crate::embeddings::build_provider(&config).unwrap(),
                llm: None,
            },
            false,
        ));
        let url = format!(
            "/v1/code/changes?repository={}&scope=working_tree&include_tests=true&limit=50&max_files=20",
            repository.display()
        );
        let response = app
            .clone()
            .oneshot(Request::builder().uri(url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
        let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(report["persistent_index_used"], false);
        assert_eq!(report["runtime_impact_proven"], false);
        assert!(
            report["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|change| change["after"][0]["name"] == "price")
        );
        let price = report["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|change| change["after"][0]["name"] == "price")
            .unwrap();
        assert_eq!(price["api_change"]["status"], "signature_changed");
        assert_eq!(price["api_change"]["breaking_change_proven"], false);
        assert_eq!(
            report["before_impact"]["affected_tests"]["safe_to_skip_unlisted_tests"],
            false
        );
        assert_eq!(
            report["after_impact"]["affected_tests"]["safe_to_skip_unlisted_tests"],
            false
        );
        assert!(
            report["after_impact"]["affected_tests"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["symbol"]["name"] == "smoke")
        );
        assert!(
            !report["after_impact"]["affected_tests"]["fallback_commands"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            std::fs::read_to_string(repository.join("src/lib.rs")).unwrap(),
            after
        );
        let forbidden = format!(
            "/v1/code/changes?repository={}&scope=working_tree",
            directory.path().display()
        );
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(forbidden)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let invalid = format!(
            "/v1/code/changes?repository={}&scope=commits",
            repository.display()
        );
        let response = app
            .oneshot(Request::builder().uri(invalid).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}
