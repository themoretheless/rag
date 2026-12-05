use super::*;
use crate::code_index::{CodeQuery, RepoMapQuery, RepoMapView, StoreCodeIntelTestExt};
use crate::{db::Store, models::Document};

struct Fixture {
    _directory: tempfile::TempDir,
    store: Store,
}
impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("maps.lin")).unwrap();
        let f = Self {
            _directory: directory,
            store,
        };
        f.project("a");
        f.store.index_code().unwrap();
        f
    }
    fn put(&self, id: &str, project: &str, path: &str, text: &str) {
        self.store
            .upsert_document(&Document {
                id: id.into(),
                uri: format!("doc://{id}"),
                wing: Some(project.into()),
                source_file: Some(path.into()),
                content: text.into(),
                ..Default::default()
            })
            .unwrap();
    }
    fn project(&self, project: &str) {
        for (id, path, text) in [
            (
                "start",
                "/p/a.py",
                "from b import middle\ndef start(): middle()\ndef lonely(): pass\n",
            ),
            (
                "middle",
                "/p/b.py",
                "from c import finish\ndef middle(): finish()\n",
            ),
            ("finish", "/p/c.py", "def finish(): pass\n"),
        ] {
            self.put(&format!("{project}-{id}"), project, path, text);
        }
    }
    fn snapshot(&self) -> CodeSnapshot {
        self.store.code_snapshot().unwrap()
    }
}
fn query(view: RepoMapView) -> RepoMapQuery {
    RepoMapQuery {
        view: Some(view),
        project: Some("a".into()),
        ..Default::default()
    }
}
fn names(result: &Value) -> BTreeSet<&str> {
    result["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect()
}

#[test]
fn execution_keeps_exact_cross_file_call_evidence_and_no_bodies() {
    let f = Fixture::new();
    let mut q = query(RepoMapView::Execution);
    q.selection.symbol = Some("start".into());
    q.selection.path = Some("/p/a.py".into());
    let r = f.snapshot().repo_map(&q);
    assert_eq!(r["status"], "graph");
    assert_eq!(names(&r), BTreeSet::from(["start", "middle", "finish"]));
    let edges = r["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 2, "{r}");
    let anchors: BTreeSet<_> = edges
        .iter()
        .map(|e| {
            (
                e["reference"]["path"].as_str().unwrap(),
                e["reference"]["line"].as_u64().unwrap(),
                e["reference"]["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        anchors,
        BTreeSet::from([("/p/a.py", 2, "middle"), ("/p/b.py", 2, "finish")])
    );
    assert!(
        edges
            .iter()
            .all(|e| e["ambiguous"] == false && e["reference"]["content_hash"].is_string())
    );
    for node in r["nodes"].as_array().unwrap() {
        assert!(node.get("body").is_none() && node.get("documentation").is_none());
    }
    assert_eq!(r["runtime_execution_proven"], false);
    assert_eq!(r["filesystem_checked"], false);
}
#[test]
fn components_are_deterministic_and_explicitly_structural() {
    let f = Fixture::new();
    let mut snapshot = f.snapshot();
    let q = query(RepoMapView::Subsystems);
    let r = snapshot.repo_map(&q);
    assert_eq!(r["components"].as_array().unwrap().len(), 2, "{r}");
    let sizes: BTreeSet<_> = r["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["symbol_ids"].as_array().unwrap().len())
        .collect();
    assert_eq!(sizes, BTreeSet::from([1, 3]));
    assert_eq!(r["components_complete"], true);
    assert_eq!(r["architecture_verified"], false);
    snapshot.symbols.reverse();
    snapshot.calls.reverse();
    assert_eq!(r, snapshot.repo_map(&q));
}
#[test]
fn project_boundaries_identical_paths_and_ambiguous_seeds_never_merge() {
    let f = Fixture::new();
    f.project("b");
    f.store.index_code().unwrap();
    let mut s = f.snapshot();
    let a = s.repo_map(&query(RepoMapView::Execution));
    assert_eq!(a["nodes"].as_array().unwrap().len(), 4);
    let foreign = s
        .symbols
        .iter()
        .find(|n| n.name == "finish" && project(&s, n) == Some("b"))
        .unwrap()
        .id
        .clone();
    let position = s
        .calls
        .iter()
        .position(|e| e.reference.document_id == "a-middle")
        .unwrap();
    s.calls[position].candidates = vec![foreign];
    let all = s.repo_map(&RepoMapQuery {
        view: Some(RepoMapView::Execution),
        ..Default::default()
    });
    assert_eq!(all["boundary_targets_excluded"], 1);
    let projects: BTreeMap<_, _> = all["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["project"].as_str().unwrap()))
        .collect();
    assert!(all["edges"].as_array().unwrap().iter().all(|e| projects
        [e["source"].as_str().unwrap()]
        == projects[e["target"].as_str().unwrap()]));
    let mut q = RepoMapQuery {
        view: Some(RepoMapView::Execution),
        selection: CodeQuery {
            symbol: Some("start".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let ambiguous = s.repo_map(&q);
    assert_eq!(ambiguous["status"], "ambiguous_seed");
    assert_eq!(ambiguous["seed_candidates_total"], 2);
    assert_eq!(ambiguous["nodes"], json!([]));
    q.selection.symbol = Some(
        s.symbols
            .iter()
            .find(|n| n.name == "start" && project(&s, n) == Some("a"))
            .unwrap()
            .id
            .clone(),
    );
    assert_eq!(s.repo_map(&q)["status"], "graph");
}
#[test]
fn stale_middle_and_scope_boundaries_cannot_bridge() {
    let f = Fixture::new();
    f.put("a-middle", "a", "/p/b.py", "def middle(): pass\n");
    let s = f.snapshot();
    let r = s.repo_map(&query(RepoMapView::Execution));
    assert!(!names(&r).contains("middle"));
    assert_eq!(r["edges"], json!([]));
    assert_eq!(r["stale_documents"], json!(["a-middle"]));
    let mut q = query(RepoMapView::Execution);
    q.path_prefix = Some("/p/a".into());
    assert!(names(&s.repo_map(&q)).is_empty());
    q.path_prefix = Some("/p/a.py".into());
    assert_eq!(names(&s.repo_map(&q)), BTreeSet::from(["start", "lonely"]));
    assert_eq!(s.repo_map(&q)["stale_documents"], json!([]));
}
#[test]
fn ambiguous_targets_require_opt_in_and_remain_labelled() {
    let f = Fixture::new();
    let mut s = f.snapshot();
    let alternative = s
        .symbols
        .iter()
        .find(|n| n.name == "lonely")
        .unwrap()
        .id
        .clone();
    let position = s
        .calls
        .iter()
        .position(|e| e.reference.document_id == "a-start")
        .unwrap();
    s.calls[position].candidates.push(alternative);
    s.calls[position].resolution = "ambiguous".into();
    let mut q = query(RepoMapView::Execution);
    q.selection.symbol = Some("start".into());
    let strict = s.repo_map(&q);
    assert_eq!(strict["edges"], json!([]));
    assert_eq!(strict["ambiguous_calls_excluded"], 1);
    q.include_ambiguous = Some(true);
    let r = s.repo_map(&q);
    let candidates: Vec<_> = r["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["reference"]["document_id"] == "a-start")
        .collect();
    assert_eq!(candidates.len(), 2);
    assert!(candidates.iter().all(|e| e["ambiguous"] == true));
    q.view = Some(RepoMapView::Subsystems);
    assert_eq!(s.repo_map(&q)["components_complete"], false);
}
#[test]
fn work_node_depth_and_edge_boundaries_are_honest() {
    let f = Fixture::new();
    let s = f.snapshot();
    let mut q = query(RepoMapView::Execution);
    q.selection.symbol = Some("start".into());
    q.max_depth = Some(1);
    let r = s.repo_map(&q);
    assert_eq!(names(&r), BTreeSet::from(["start", "middle"]));
    assert_eq!(r["depth_limit_reached"], true);
    assert_eq!(r["components_complete"], false);
    q.max_depth = None;
    q.selection.limit = Some(1);
    let r = s.repo_map(&q);
    assert_eq!(names(&r), BTreeSet::from(["start"]));
    assert_eq!(r["nodes_truncated"], true);
    assert_eq!(r["edges"], json!([]));
    q.max_work = Some(1);
    let r = s.repo_map(&q);
    assert_eq!(r["status"], "work_limit_reached");
    assert_eq!(r["work"], 1);
    assert_eq!(r["work_exhausted"], true);
    assert_eq!(r["nodes"], json!([]));
}

#[test]
fn component_work_and_diagnostic_payloads_are_bounded() {
    let f = Fixture::new();
    let mut s = f.snapshot();
    let mut q = query(RepoMapView::Subsystems);
    q.max_work = Some(9);
    let partial = s.repo_map(&q);
    assert_eq!(partial["work_exhausted"], true);
    assert_eq!(partial["components_truncated"], true);
    assert_eq!(partial["components_complete"], false);
    assert!(partial["work"].as_u64().unwrap() <= 9);
    for n in 0..75 {
        let id = format!("missing-{n}");
        s.document_scopes.insert(
            id.clone(),
            crate::code_index::DocumentScope {
                path: format!("/p/missing-{n}.py"),
                project: Some("a".into()),
            },
        );
        s.unindexed_documents.push(id);
    }
    q.max_work = None;
    let r = s.repo_map(&q);
    assert_eq!(r["unindexed_documents"].as_array().unwrap().len(), 50);
    assert_eq!(r["unindexed_documents_total"], 75);
    assert_eq!(r["diagnostics_truncated"], true);
    assert_eq!(r["components_complete"], false);
}

#[test]
fn edge_output_cap_preserves_source_witnesses_and_endpoint_closure() {
    let f = Fixture::new();
    let mut body = String::from("from b import middle\ndef start():\n");
    body.push_str(&"    middle()\n".repeat(2005));
    f.put("a-start", "a", "/p/a.py", &body);
    f.store.index_code().unwrap();
    let s = f.snapshot();
    let mut q = query(RepoMapView::Execution);
    q.selection.symbol = Some("start".into());
    let r = s.repo_map(&q);
    assert_eq!(r["edges"].as_array().unwrap().len(), 2000);
    assert_eq!(r["edges_truncated"], true);
    let ids: BTreeSet<_> = r["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert!(
        r["edges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| ids.contains(e["source"].as_str().unwrap())
                && ids.contains(e["target"].as_str().unwrap()))
    );
    assert!(
        r["edges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["reference"]["path"] == "/p/a.py" && e["reference"]["name"] == "middle")
    );
}

#[test]
fn subsystem_seed_discovers_incoming_component_without_reversing_call_evidence() {
    let f = Fixture::new();
    let s = f.snapshot();
    let mut q = query(RepoMapView::Execution);
    q.selection.symbol = Some("finish".into());
    assert_eq!(names(&s.repo_map(&q)), BTreeSet::from(["finish"]));
    q.view = Some(RepoMapView::Subsystems);
    let r = s.repo_map(&q);
    assert_eq!(names(&r), BTreeSet::from(["start", "middle", "finish"]));
    assert_eq!(r["seed_direction"], "both");
    assert_eq!(r["edges"].as_array().unwrap().len(), 2);
    assert_eq!(r["components"].as_array().unwrap().len(), 1);
    assert_eq!(r["components_complete"], true);
}
