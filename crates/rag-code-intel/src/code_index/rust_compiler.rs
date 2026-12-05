//! Optional, source-pinned rust-analyzer definition snapshots. Queries do no I/O.
use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path};

pub const SUFFIX: &str = ".rust-semantics.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub path: String,
    pub line: usize,
    pub column: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub definitions: Vec<Definition>,
    pub state: String,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureView {
    #[default]
    Normal,
    Tests,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    #[serde(default)]
    pub view: CaptureView,
    pub kind: String,
    pub root: String,
    pub provider: String,
    pub provider_version: String,
    pub provider_sha256: String,
    pub cargo_options: Vec<String>,
    pub configuration: Value,
    pub files: BTreeMap<String, String>,
    pub sites: Vec<Site>,
    pub capture: Value,
}

fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && Path::new(path)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
}
fn has_file_name(path: &str, name: &str) -> bool {
    Path::new(path).file_name().and_then(|n| n.to_str()) == Some(name)
}

fn input(path: &str) -> bool {
    path.ends_with(".rs")
        || has_file_name(path, "Cargo.toml")
        || has_file_name(path, "Cargo.lock")
        || has_file_name(path, "rust-toolchain.toml")
        || (path == ".cargo/config.toml" || path.ends_with("/.cargo/config.toml"))
}
pub(super) fn config_input(path: &str) -> bool {
    has_file_name(path, "Cargo.lock")
        || has_file_name(path, "rust-toolchain.toml")
        || (path == ".cargo/config.toml" || path.ends_with("/.cargo/config.toml"))
}
pub(super) fn decode(source: &str) -> Result<Artifact> {
    if source.len() > 8 * 1024 * 1024 {
        return Err(AppError::config("compiler artifact exceeds 8 MiB"));
    }
    let a: Artifact = serde_json::from_str(source)?;
    if a.kind != "rag.rust.compiler.v1"
        || a.provider != "rust-analyzer"
        || !Path::new(&a.root).is_absolute()
        || a.files.is_empty()
        || a.files.len() > 4096
        || a.sites.len() > 20_000
        || a.provider_version.is_empty()
        || a.provider_sha256.len() != 64
        || !a.provider_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || a.files.iter().any(|(p, h)| {
            !relative(p) || !input(p) || h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit())
        })
        || a.sites.iter().any(|s| {
            !a.files.contains_key(&s.path)
                || s.definitions.len() > 16
                || !matches!(
                    s.state.as_str(),
                    "resolved" | "unresolved" | "external" | "error"
                )
                || s.definitions.iter().any(|d| !a.files.contains_key(&d.path))
        })
    {
        return Err(AppError::config("invalid compiler artifact contract"));
    }
    let mut seen = HashSet::new();
    if a.sites
        .iter()
        .any(|s| !seen.insert((&s.path, s.line, s.column)))
    {
        return Err(AppError::config("duplicate compiler occurrence"));
    }
    Ok(a)
}

pub(super) fn anchors(root: Node, symbols: &[Symbol]) -> HashMap<usize, [usize; 2]> {
    let starts: HashSet<_> = symbols.iter().map(|s| s.start_byte).collect();
    let mut result = HashMap::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if starts.contains(&node.start_byte()) {
            if let Some(name) = node.child_by_field_name("name") {
                let p = name.start_position();
                result.insert(node.start_byte(), [p.row, p.column]);
            }
        }
        let mut cursor = node.walk();
        stack.extend(node.named_children(&mut cursor));
    }
    result
}

/// Explicit client-side capture preparation; unlike graph queries this reads files.
pub fn prepare(root: &Path) -> Result<Value> {
    prepare_for_view(root, CaptureView::Normal)
}

pub fn prepare_for_view(root: &Path, view: CaptureView) -> Result<Value> {
    let root = root.canonicalize()?;
    let mut todo = vec![root.clone()];
    let mut texts = BTreeMap::new();
    let mut files = BTreeMap::new();
    let mut docs = HashMap::new();
    let mut bytes = 0;
    while let Some(directory) = todo.pop() {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let path = entry.path();
            if ty.is_symlink() {
                return Err(AppError::config(
                    "symlinks are not admitted to compiler capture",
                ));
            }
            if ty.is_dir() {
                if !matches!(
                    entry.file_name().to_str(),
                    Some(".git" | "target" | "node_modules" | ".rag" | ".gitnexus")
                ) {
                    todo.push(path);
                }
                continue;
            }
            let name = path
                .strip_prefix(&root)
                .map_err(|_| AppError::config("capture path escaped root"))?
                .to_string_lossy()
                .replace('\\', "/");
            if !ty.is_file() || !input(&name) {
                continue;
            }
            let mut text = String::new();
            std::fs::File::open(&path)?
                .take((32 * 1024 * 1024 - bytes + 1) as u64)
                .read_to_string(&mut text)?;
            bytes += text.len();
            if files.len() >= 4096 || bytes > 32 * 1024 * 1024 {
                return Err(AppError::config("compiler capture input limit"));
            }
            let mut d = parse(&name, &path.to_string_lossy(), &text, 1)?;
            d.project = Some("compiler-capture".into());
            files.insert(name.clone(), content_hash(&text));
            texts.insert(name.clone(), text);
            docs.insert(name, d);
        }
    }
    let manifest = docs
        .get("Cargo.toml")
        .ok_or_else(|| AppError::config("capture requires root Cargo.toml"))?;
    let (options, mut configuration) = match rust_cargo::build_input(manifest) {
        Some(Ok(input)) => (input.command_options(), serde_json::to_value(input)?),
        Some(Err(_)) => return Err(AppError::config("invalid captured Rust configuration")),
        None => (vec![], Value::Null),
    };
    if view == CaptureView::Tests {
        if files
            .keys()
            .filter(|path| has_file_name(path, "Cargo.toml"))
            .count()
            != 1
            || !rust_cargo::compiler_test_capture_supported(manifest)
            || configuration.get("target_kind").and_then(Value::as_str) != Some("lib")
        {
            return Err(AppError::config(
                "compiler test capture requires one configured ordinary library without package dependencies",
            ));
        }
        rust_cfg::prepare_test_view(&mut docs);
        configuration = rust_cargo::build_input(docs.get("Cargo.toml").unwrap())
            .and_then(|input| input.as_ref().ok())
            .and_then(|input| serde_json::to_value(input).ok())
            .ok_or_else(|| AppError::config("compiler test configuration unavailable"))?;
    }
    rust_cfg::apply(&mut docs);
    let mut sites = BTreeMap::new();
    for (path, d) in &docs {
        if !path.ends_with(".rs") || d.parse_errors {
            continue;
        }
        for r in &d.references {
            sites.insert(
                (
                    path.clone(),
                    r.line.saturating_sub(1),
                    r.column.saturating_sub(1),
                ),
                Site {
                    path: path.clone(),
                    line: r.line.saturating_sub(1),
                    column: r.column.saturating_sub(1),
                    definitions: vec![],
                    state: "unresolved".into(),
                },
            );
        }
    }
    if sites.len() > 20_000 {
        return Err(AppError::config("compiler capture occurrence limit"));
    }
    Ok(
        json!({"view":view,"root":root,"files":files,"texts":texts,"sites":sites.into_values().collect::<Vec<_>>(),"cargo_options":options,"configuration":configuration}),
    )
}

/// Overlay only exact captured name anchors; never creates missing definitions.
pub(super) fn apply(
    symbols: &[Symbol],
    docs: &HashMap<String, IndexedDocument>,
    edges: &mut [CallEdge],
    test_view: bool,
) -> Value {
    let selected_view = if test_view {
        CaptureView::Tests
    } else {
        CaptureView::Normal
    };
    let mut reports = vec![];
    let artifacts: Vec<_> = docs
        .iter()
        .filter(|(_, d)| d.rust_compiler.is_some())
        .collect();
    if artifacts.len() > 128 {
        return json!({"status":"artifact_limit_exceeded","artifact_count":artifacts.len()});
    }
    let artifacts: Vec<_> = artifacts
        .into_iter()
        .filter(|(_, document)| {
            document
                .rust_compiler
                .as_ref()
                .is_some_and(|artifact| artifact.view == selected_view)
        })
        .collect();
    if test_view && artifacts.is_empty() {
        return json!({"backend":"rust_analyzer_snapshot","view":selected_view,"status":"unavailable_in_test_view","artifacts":[]});
    }
    for (artifact_id, d) in &artifacts {
        let a = d.rust_compiler.as_ref().unwrap();
        let joined = |p: &str| Path::new(&a.root).join(p).to_string_lossy().into_owned();
        let in_scope = |doc: &IndexedDocument| {
            doc.project == d.project && Path::new(&doc.path).strip_prefix(&a.root).is_ok()
        };
        let mut by_path: HashMap<&str, Vec<&IndexedDocument>> = HashMap::new();
        for doc in docs.values().filter(|doc| in_scope(doc)) {
            by_path.entry(&doc.path).or_default().push(doc);
        }
        let expected: HashSet<_> = a.files.keys().map(|p| joined(p)).collect();
        let mut stale = vec![];
        for (path, hash) in &a.files {
            let found = by_path.get(joined(path).as_str());
            if !found.is_some_and(|items| items.len() == 1 && items[0].hash == *hash) {
                stale.push(path.clone());
            }
        }
        for doc in docs
            .values()
            .filter(|doc| in_scope(doc) && input(&doc.path))
        {
            if !expected.contains(&doc.path) {
                stale.push(doc.path.clone());
            }
        }
        let manifest = docs
            .values()
            .find(|doc| in_scope(doc) && doc.path == joined("Cargo.toml"));
        let options = manifest
            .and_then(|m| rust_cargo::build_input(m))
            .and_then(|i| i.as_ref().ok())
            .map(|i| i.command_options())
            .unwrap_or_default();
        let configuration = manifest
            .and_then(|m| rust_cargo::build_input(m))
            .and_then(|i| i.as_ref().ok())
            .and_then(|i| serde_json::to_value(i).ok())
            .unwrap_or(Value::Null);
        let config_matches =
            manifest.is_some() && options == a.cargo_options && configuration == a.configuration;
        let overlapping = artifacts
            .iter()
            .filter(|(_, other)| {
                other.project == d.project
                    && other.rust_compiler.as_ref().is_some_and(|b| {
                        Path::new(&a.root).starts_with(&b.root)
                            || Path::new(&b.root).starts_with(&a.root)
                    })
            })
            .count()
            > 1;
        let test_scope_supported = !test_view
            || (a
                .files
                .keys()
                .filter(|path| has_file_name(path, "Cargo.toml"))
                .count()
                == 1
                && manifest.is_some_and(rust_cargo::compiler_test_capture_supported)
                && configuration.get("target_kind").and_then(Value::as_str) == Some("lib"));
        if !stale.is_empty() || !config_matches || overlapping || !test_scope_supported {
            let count = stale.len();
            stale.truncate(128);
            reports.push(json!({"artifact_id":artifact_id,"status":"rejected","stale_inputs":stale,"stale_input_count":count,"configuration_matches":config_matches,"overlapping_artifacts":overlapping,"view":a.view,"test_scope_supported":test_scope_supported}));
            continue;
        }
        let mut definitions: HashMap<(String, usize, usize), Vec<String>> = HashMap::new();
        for s in symbols {
            if let Some(doc) = docs.get(&s.document_id).filter(|doc| in_scope(doc)) {
                if let Some([line, column]) = doc.rust_definition_positions.get(&s.start_byte) {
                    definitions
                        .entry((s.path.clone(), *line, *column))
                        .or_default()
                        .push(s.id.clone());
                }
            }
        }
        let sites: HashMap<_, _> = a
            .sites
            .iter()
            .map(|s| ((joined(&s.path), s.line, s.column), s))
            .collect();
        let mut accepted = 0;
        let mut disagreements = vec![];
        let mut disagreement_count = 0;
        let mut unmapped = 0;
        for edge in edges.iter_mut() {
            let r = &edge.reference;
            if !docs.get(&r.document_id).is_some_and(in_scope) {
                continue;
            }
            let Some(site) = sites.get(&(
                r.path.clone(),
                r.line.saturating_sub(1),
                r.column.saturating_sub(1),
            )) else {
                continue;
            };
            if site.state != "resolved" || site.definitions.is_empty() {
                continue;
            }
            let mut targets = vec![];
            let mut missing = false;
            for target in &site.definitions {
                match definitions.get(&(joined(&target.path), target.line, target.column)) {
                    Some(ids) if ids.len() == 1 => targets.push(ids[0].clone()),
                    _ => missing = true,
                }
            }
            if missing {
                unmapped += 1;
                continue;
            }
            targets.sort();
            targets.dedup();
            let mut ast = edge.candidates.clone();
            ast.sort();
            ast.dedup();
            if ast != targets {
                disagreement_count += 1;
                if disagreements.len() < 128 {
                    disagreements.push(json!({"path":r.path,"line":r.line,"column":r.column,"ast_candidates":ast,"compiler_candidates":targets}));
                }
            }
            edge.candidates = targets;
            edge.resolution = "resolved_static".into();
            if edge.candidates.len() > 1 {
                edge.resolution = "ambiguous".into();
            }
            edge.provenance = "compiler_snapshot";
            edge.resolution_basis = "rust_analyzer_definition".into();
            accepted += 1;
        }
        reports.push(json!({"artifact_id":artifact_id,"artifact_hash":d.hash,"status":"applied","view":a.view,"provider":a.provider,"provider_version":a.provider_version,"accepted_sites":accepted,"unmapped_sites":unmapped,"disagreements":disagreements,"disagreement_count":disagreement_count,"disagreements_truncated":disagreement_count>disagreements.len()}));
    }
    json!({"backend":"rust_analyzer_snapshot","view":selected_view,"artifacts":reports,"runtime_dispatch_verified":false,"external_dependency_freshness_verified":false,"queries_execute_compiler":false})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (HashMap<String, IndexedDocument>, Vec<Symbol>, Artifact) {
        let source = "fn first() {}\nfn second() {}\nfn caller() { first(); }\n";
        let mut docs = HashMap::new();
        for (id, path, text) in [
            (
                "manifest",
                "/fixture/Cargo.toml",
                "[package]\nname='fixture'\nversion='0.1.0'\n",
            ),
            ("lib", "/fixture/src/lib.rs", source),
        ] {
            let mut d = parse(id, path, text, 1).unwrap();
            d.project = Some("fixture".into());
            docs.insert(id.into(), d);
        }
        let symbols = docs.values().flat_map(|d| d.symbols.clone()).collect();
        let artifact = Artifact {
            view: CaptureView::Normal,
            kind: "rag.rust.compiler.v1".into(),
            root: "/fixture".into(),
            provider: "rust-analyzer".into(),
            provider_version: "fixture-provider".into(),
            provider_sha256: "0".repeat(64),
            cargo_options: vec![],
            configuration: Value::Null,
            files: BTreeMap::from([
                ("Cargo.toml".into(), docs["manifest"].hash.clone()),
                ("src/lib.rs".into(), docs["lib"].hash.clone()),
            ]),
            sites: vec![Site {
                path: "src/lib.rs".into(),
                line: 2,
                column: 14,
                definitions: vec![Definition {
                    path: "src/lib.rs".into(),
                    line: 0,
                    column: 3,
                }],
                state: "resolved".into(),
            }],
            capture: json!({"test":true}),
        };
        (docs, symbols, artifact)
    }
    fn insert(docs: &mut HashMap<String, IndexedDocument>, artifact: &Artifact, id: &str) {
        let mut d = parse(
            id,
            "/fixture/capture.rust-semantics.json",
            &serde_json::to_string(artifact).unwrap(),
            1,
        )
        .unwrap();
        d.project = Some("fixture".into());
        docs.insert(id.into(), d);
    }
    #[test]
    fn compiler_overlay_reports_disagreement_and_keeps_source_identity() {
        let (mut docs, symbols, a) = fixture();
        insert(&mut docs, &a, "artifact");
        let mut edges = resolve::references(&symbols, &docs);
        let call = edges.iter_mut().find(|e| e.reference.is_call).unwrap();
        call.candidates = vec![
            symbols
                .iter()
                .find(|s| s.name == "second")
                .unwrap()
                .id
                .clone(),
        ];
        let report = apply(&symbols, &docs, &mut edges, false);
        let call = edges.iter().find(|e| e.reference.is_call).unwrap();
        assert_eq!(
            call.candidates,
            [symbols
                .iter()
                .find(|s| s.name == "first")
                .unwrap()
                .id
                .clone()]
        );
        assert_eq!(call.provenance, "compiler_snapshot");
        assert_eq!(
            report["artifacts"][0]["disagreements"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
    #[test]
    fn compiler_overlay_rejects_stale_configuration_and_overlapping_snapshots() {
        for mode in ["source", "configuration", "overlap", "new_file"] {
            let (mut docs, symbols, mut a) = fixture();
            if mode == "source" {
                a.files.insert("src/lib.rs".into(), "f".repeat(64));
            }
            if mode == "configuration" {
                a.configuration = json!({"features":["wrong"]});
            }
            insert(&mut docs, &a, "artifact");
            if mode == "overlap" {
                insert(&mut docs, &a, "another");
            }
            if mode == "new_file" {
                let mut extra = parse("new", "/fixture/src/new.rs", "fn added(){}", 1).unwrap();
                extra.project = Some("fixture".into());
                docs.insert("new".into(), extra);
            }
            let mut edges = resolve::references(&symbols, &docs);
            let report = apply(&symbols, &docs, &mut edges, false);
            assert_eq!(report["artifacts"][0]["status"], "rejected", "{mode}");
            assert!(edges.iter().all(|e| e.provenance != "compiler_snapshot"));
        }
    }
    #[test]
    fn compiler_normal_and_test_roots_are_isolated_and_overlap_is_per_view() {
        let (mut docs, _, mut normal) = fixture();
        let metadata = "[package]\nname='fixture'\nversion='0.1.0'\n[package.metadata.rag.graph]\nversion=1\ntarget_kind='lib'\ndefault_features=true\nfeatures=[]\ncfg_flags=[]\n";
        let mut manifest = parse("manifest", "/fixture/Cargo.toml", metadata, 1).unwrap();
        manifest.project = Some("fixture".into());
        normal
            .files
            .insert("Cargo.toml".into(), manifest.hash.clone());
        normal.configuration = serde_json::to_value(
            rust_cargo::build_input(&manifest)
                .unwrap()
                .as_ref()
                .unwrap(),
        )
        .unwrap();
        docs.insert("manifest".into(), manifest);
        let mut configured_tests = docs.clone();
        rust_cfg::prepare_test_view(&mut configured_tests);
        let mut tests = normal.clone();
        tests.view = CaptureView::Tests;
        tests.configuration = serde_json::to_value(
            rust_cargo::build_input(&configured_tests["manifest"])
                .unwrap()
                .as_ref()
                .unwrap(),
        )
        .unwrap();
        tests.sites[0].definitions[0].line = 1;
        insert(&mut docs, &normal, "normal_capture");
        insert(&mut docs, &tests, "test_capture");
        let symbols: Vec<_> = docs
            .values()
            .flat_map(|document| document.symbols.clone())
            .collect();
        let first = symbols
            .iter()
            .find(|symbol| symbol.name == "first")
            .unwrap();
        let second = symbols
            .iter()
            .find(|symbol| symbol.name == "second")
            .unwrap();
        let mut normal_edges = resolve::references(&symbols, &docs);
        let normal_report = apply(&symbols, &docs, &mut normal_edges, false);
        assert_eq!(normal_report["artifacts"].as_array().unwrap().len(), 1);
        assert_eq!(normal_report["artifacts"][0]["status"], "applied");
        assert_eq!(normal_edges[0].candidates, vec![first.id.clone()]);
        let mut test_docs = docs.clone();
        rust_cfg::prepare_test_view(&mut test_docs);
        let mut test_edges = resolve::references(&symbols, &test_docs);
        let test_report = apply(&symbols, &test_docs, &mut test_edges, true);
        assert_eq!(test_report["artifacts"].as_array().unwrap().len(), 1);
        assert_eq!(test_report["artifacts"][0]["status"], "applied");
        assert_eq!(test_report["artifacts"][0]["view"], "tests");
        assert_eq!(test_edges[0].candidates, vec![second.id.clone()]);
        assert_eq!(test_edges[0].provenance, "compiler_snapshot");
        insert(&mut test_docs, &tests, "duplicate_test_capture");
        let rejected = apply(&symbols, &test_docs, &mut test_edges, true);
        assert!(
            rejected["artifacts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|artifact| artifact["status"] == "rejected"
                    && artifact["overlapping_artifacts"] == true)
        );
        let untouched = apply(&symbols, &docs, &mut normal_edges, false);
        assert_eq!(untouched["artifacts"][0]["status"], "applied");
    }

    #[test]
    fn compiler_test_prepare_rejects_package_dependencies_but_normal_is_unchanged() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("src")).unwrap();
        std::fs::write(root.path().join("src/lib.rs"), "pub fn api() {}\n").unwrap();
        std::fs::write(root.path().join("Cargo.toml"), "[package]\nname='fixture'\nversion='0.1.0'\n[dependencies]\nother='1'\n[package.metadata.rag.graph]\nversion=1\ntarget_kind='lib'\n").unwrap();
        assert!(prepare(root.path()).is_ok());
        assert!(prepare_for_view(root.path(), CaptureView::Tests).is_err());
    }

    #[test]
    fn compiler_artifact_accepts_explicit_test_view_and_legacy_defaults_normal() {
        let (_, _, artifact) = fixture();
        let mut value = serde_json::to_value(artifact).unwrap();
        value["view"] = json!("tests");
        assert!(
            decode(&value.to_string()).is_ok(),
            "explicit selected test view is part of the capture contract"
        );
        value.as_object_mut().unwrap().remove("view");
        assert_eq!(
            serde_json::to_value(decode(&value.to_string()).unwrap()).unwrap()["view"],
            "normal"
        );
        value["view"] = json!("unsupported");
        assert!(decode(&value.to_string()).is_err());
    }

    #[test]
    fn compiler_overlay_does_not_invent_unmapped_definitions_or_cross_projects() {
        let (mut docs, symbols, mut a) = fixture();
        a.sites[0].definitions[0].column = 4;
        insert(&mut docs, &a, "artifact");
        let mut edges = resolve::references(&symbols, &docs);
        let report = apply(&symbols, &docs, &mut edges, false);
        assert_eq!(report["artifacts"][0]["unmapped_sites"], 1);
        assert!(edges.iter().all(|e| e.provenance != "compiler_snapshot"));
        docs.get_mut("artifact").unwrap().project = Some("other".into());
        let report = apply(&symbols, &docs, &mut edges, false);
        assert_eq!(report["artifacts"][0]["status"], "rejected");
        assert_eq!(
            apply(&symbols, &docs, &mut edges, true)["status"],
            "unavailable_in_test_view"
        );
    }
    #[test]
    fn compiler_snapshot_roundtrips_history_noop_and_full_recomputation() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("compiler.lin")).unwrap();
        let (docs, _, artifact) = fixture();
        let mut inputs: Vec<_> = docs
            .iter()
            .map(|(id, d)| {
                (
                    id.clone(),
                    d.path.clone(),
                    if id == "manifest" {
                        "[package]\nname='fixture'\nversion='0.1.0'\n".to_owned()
                    } else {
                        "fn first() {}\nfn second() {}\nfn caller() { first(); }\n".to_owned()
                    },
                )
            })
            .collect();
        inputs.push((
            "artifact".into(),
            "/fixture/capture.rust-semantics.json".into(),
            serde_json::to_string(&artifact).unwrap(),
        ));
        for (id, path, content) in inputs {
            store
                .upsert_document(&crate::models::Document {
                    id,
                    uri: format!("file://{path}"),
                    source_file: Some(path),
                    content,
                    wing: Some("fixture".into()),
                    revision: 1,
                    ..Default::default()
                })
                .unwrap();
        }
        let first = store.index_code().unwrap();
        let graph = super::super::history::frozen_graph(
            &*store.read().unwrap(),
            first.index_revision.unwrap(),
        )
        .unwrap();
        assert_eq!(graph["rust_compiler"]["artifacts"][0]["status"], "applied");
        assert!(
            graph["references"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["provenance"] == "compiler_snapshot")
        );
        let noop = store.index_code().unwrap();
        assert!(!noop.revision_created);
        let full = store
            .index_code_with_options(&IndexOptions {
                force_full_resolution: true,
            })
            .unwrap();
        assert_eq!(full.index_revision, first.index_revision);
        assert_eq!(full.resolution.unwrap().equivalent_to_existing, Some(true));
        assert_eq!(
            super::super::history::frozen_graph(
                &*store.read().unwrap(),
                first.index_revision.unwrap()
            )
            .unwrap(),
            graph
        );
    }
    #[test]
    fn compiler_contract_refuses_paths_duplicates_and_unknown_fields() {
        let (_, _, a) = fixture();
        let value = serde_json::to_value(a).unwrap();
        for mode in ["path", "duplicate", "unknown"] {
            let mut v = value.clone();
            if mode == "path" {
                v["sites"][0]["path"] = json!("../escape.rs");
            }
            if mode == "duplicate" {
                let second = v["sites"][0].clone();
                v["sites"].as_array_mut().unwrap().push(second);
            }
            if mode == "unknown" {
                v["run_shell"] = json!(true);
            }
            assert!(decode(&v.to_string()).is_err(), "{mode}");
        }
    }

    #[test]
    fn manifest_and_config_input_require_path_boundaries() {
        assert!(input("Cargo.toml"));
        assert!(input("crates/foo/Cargo.toml"));
        assert!(!input("fooCargo.toml"));
        assert!(!input("crates/old_Cargo.lock"));
        assert!(config_input("Cargo.lock"));
        assert!(config_input(".cargo/config.toml"));
        assert!(config_input("crates/sub/.cargo/config.toml"));
        assert!(!config_input("bad_rust-toolchain.toml"));
    }
}
