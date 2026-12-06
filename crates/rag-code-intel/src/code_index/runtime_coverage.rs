//! Admitted per-test LLVM line observations; never a proof that other tests are safe to omit.
use super::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const SUFFIX: &str = ".rust-coverage.json";
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub kind: String,
    pub root: String,
    pub files: BTreeMap<String, String>,
    pub configuration: Value,
    pub provider: String,
    pub provider_version: String,
    pub compiler_version: String,
    pub tests: Vec<TestRun>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestRun {
    pub path: String,
    pub name: String,
    pub line: usize,
    pub harness_name: String,
    pub command: Vec<String>,
    pub exit_code: i32,
    pub covered_lines: BTreeMap<String, Vec<usize>>,
}
/// Artifacts admitted into one snapshot. Overflow is a truncation, not a defect.
pub(super) const RECORD_CAP: usize = 128;

#[derive(Debug, Default)]
pub(super) struct Evidence {
    pub records: Vec<(Option<String>, Artifact)>,
    pub rejected: usize,
    /// Artifacts dropped without decoding because the record cap was already
    /// full; malformed overflow lands here too. Kept apart from `rejected` so a
    /// large admitted corpus is never reported as malformed input.
    pub beyond_cap: usize,
}
fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && Path::new(path)
            .components()
            .all(|p| matches!(p, std::path::Component::Normal(_)))
}
fn input(path: &str) -> bool {
    path.ends_with(".rs") || rust_compiler::config_input(path) || rust_cargo::manifest(path)
}
pub fn decode(text: &str) -> Result<Artifact> {
    if text.len() > 8 * 1024 * 1024 {
        return Err(AppError::config("coverage artifact size limit"));
    }
    let a: Artifact = serde_json::from_str(text)?;
    if a.kind != "rag.rust.coverage.v1"
        || a.provider != "llvm-cov"
        || a.provider_version.is_empty()
        || a.compiler_version.is_empty()
        || !Path::new(&a.root).is_absolute()
        || !a.files.contains_key("Cargo.toml")
        || a.files.len() > 4096
        || a.tests.is_empty()
        || a.tests.len() > 1000
    {
        return Err(AppError::config("invalid runtime coverage identity"));
    }
    if a.files.iter().any(|(p, h)| {
        !relative(p) || !input(p) || h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit())
    }) {
        return Err(AppError::config("invalid coverage source inventory"));
    }
    let mut tests = BTreeSet::new();
    let mut total = 0usize;
    for t in &a.tests {
        if !a.files.contains_key(&t.path)
            || !t.path.ends_with(".rs")
            || t.name.is_empty()
            || t.harness_name.is_empty()
            || t.line == 0
            || t.exit_code != 0
            || t.command.is_empty()
            || t.command.len() > 128
            || !tests.insert((&t.path, t.line, &t.name))
        {
            return Err(AppError::config(
                "invalid or duplicate completed coverage test",
            ));
        }
        for (path, lines) in &t.covered_lines {
            total = total.saturating_add(lines.len());
            if !a.files.contains_key(path)
                || !path.ends_with(".rs")
                || lines.contains(&0)
                || lines.windows(2).any(|w| w[0] >= w[1])
                || total > 200000
            {
                return Err(AppError::config("invalid coverage line observations"));
            }
        }
    }
    Ok(a)
}
/// Native inventory used by the explicit collector, not by graph queries.
pub fn prepare(root: &Path) -> Result<Value> {
    let mut result = rust_compiler::prepare(root)?;
    let mut docs = HashMap::new();
    for (path, text) in result["texts"].as_object().unwrap() {
        if !path.ends_with(".rs") {
            continue;
        }
        let absolute = Path::new(result["root"].as_str().unwrap()).join(path);
        let mut doc = parse(path, &absolute.to_string_lossy(), text.as_str().unwrap(), 1)?;
        doc.project = Some("coverage".into());
        docs.insert(path.clone(), doc);
    }
    let symbols: Vec<_> = docs.values().flat_map(|d| d.symbols.clone()).collect();
    let entries = analysis::entrypoints(&symbols, &docs);
    let tests:Vec<_>=entries.iter().filter(|e|e.kind=="test_function").filter_map(|e|{
        let s=symbols.iter().find(|s|Some(&s.id)==e.symbol_id.as_ref())?;
        Some(json!({"path":Path::new(&s.path).strip_prefix(result["root"].as_str()?).ok()?.to_string_lossy(),"name":s.name,"qualified_name":s.qualified_name,"line":s.start_line}))
    }).collect();
    result["tests"] = json!(tests);
    Ok(result)
}

pub(super) fn query(
    snapshot: &CodeSnapshot,
    selectors: &[String],
    project: Option<&str>,
    limit: usize,
    budget: usize,
) -> Value {
    let excluded: BTreeSet<_> = snapshot
        .stale_documents
        .iter()
        .chain(&snapshot.unindexed_documents)
        .chain(&snapshot.parse_errors)
        .collect();
    let mut reports = Vec::new();
    let mut selected = Vec::new();
    let mut accepted = 0;
    let mut work = snapshot
        .symbols
        .len()
        .saturating_add(snapshot.entrypoints.len());
    let mut exhausted = work > budget;
    let by_id: HashMap<_, _> = if exhausted {
        HashMap::new()
    } else {
        snapshot
            .symbols
            .iter()
            .map(|s| (s.id.as_str(), s))
            .collect()
    };
    let test_ids: HashSet<_> = snapshot
        .entrypoints
        .iter()
        .filter(|e| e.kind == "test_function")
        .filter_map(|e| e.symbol_id.as_deref())
        .collect();
    let mut by_test: HashMap<_, Vec<&Symbol>> = HashMap::new();
    for symbol in by_id.values() {
        if test_ids.contains(symbol.id.as_str()) {
            let owner = snapshot
                .document_scopes
                .get(&symbol.document_id)
                .and_then(|d| d.project.as_deref());
            by_test
                .entry((
                    owner,
                    symbol.path.as_str(),
                    symbol.name.as_str(),
                    symbol.start_line,
                ))
                .or_default()
                .push(*symbol);
        }
    }

    for (owner, a) in &snapshot.runtime_coverage.records {
        if project.is_some_and(|p| owner.as_deref() != Some(p)) {
            continue;
        }
        work = work
            .saturating_add(snapshot.document_scopes.len())
            .saturating_add(a.tests.len().saturating_mul(selectors.len() + 1));
        if work > budget {
            exhausted = true;
            reports
                .push(json!({"root":a.root,"status":"rejected","reason":"work_budget_exhausted"}));
            break;
        }
        let mut inventory = BTreeMap::new();
        let mut duplicates = false;
        for (id, scope) in &snapshot.document_scopes {
            if scope.project != *owner {
                continue;
            }
            let Ok(path) = Path::new(&scope.path).strip_prefix(&a.root) else {
                continue;
            };
            let path = path.to_string_lossy().replace('\\', "/");
            if !input(&path) {
                continue;
            }
            if excluded.contains(id) {
                duplicates = true;
            }
            if let Some((_, hash)) = snapshot.document_fingerprints.get(id) {
                duplicates |= inventory.insert(path, hash.clone()).is_some();
            } else {
                duplicates = true;
            }
        }
        if duplicates || inventory != a.files {
            reports.push(json!({"root":a.root,"status":"rejected","reason":"stale_missing_extra_or_duplicate_inputs"}));
            continue;
        }
        let manifest = Path::new(&a.root)
            .join("Cargo.toml")
            .to_string_lossy()
            .to_string();
        if snapshot.coverage_configurations.get(&manifest) != Some(&a.configuration)
            || a.configuration.get("invalid").is_some()
        {
            reports
                .push(json!({"root":a.root,"status":"rejected","reason":"configuration_mismatch"}));
            continue;
        }
        // All manifest/config bytes are pinned. Assertions describe historical
        // observations, not independently attested compiler/dependency freshness.
        let mut seeds = Vec::new();
        let mut bad = false;
        for selector in selectors {
            let Some(symbol) = by_id.get(selector.as_str()).copied().filter(|s| {
                snapshot
                    .document_scopes
                    .get(&s.document_id)
                    .is_some_and(|d| d.project == *owner)
                    && Path::new(&s.path).starts_with(&a.root)
            }) else {
                bad = true;
                break;
            };
            seeds.push(symbol);
        }
        if bad || seeds.is_empty() {
            reports.push(
                json!({"root":a.root,"status":"rejected","reason":"ambiguous_or_missing_seeds"}),
            );
            continue;
        }
        let mut test_symbols = Vec::new();
        for t in &a.tests {
            let path = Path::new(&a.root).join(&t.path);
            let matches = by_test.get(&(
                owner.as_deref(),
                path.to_str().unwrap_or(""),
                t.name.as_str(),
                t.line,
            ));
            let Some(matches) = matches.filter(|m| m.len() == 1) else {
                bad = true;
                break;
            };
            test_symbols.push(matches[0]);
        }
        if bad {
            reports.push(
                json!({"root":a.root,"status":"rejected","reason":"test_identity_unavailable"}),
            );
            continue;
        }
        accepted += 1;
        reports.push(json!({"root":a.root,"status":"admitted","tests":a.tests.len(),"provider":a.provider,"compiler_version":a.compiler_version}));
        for (t, symbol) in a.tests.iter().zip(test_symbols) {
            let mut witnesses = Vec::new();
            for seed in &seeds {
                let relative = Path::new(&seed.path)
                    .strip_prefix(&a.root)
                    .unwrap()
                    .to_string_lossy();
                if let Some(lines) = t.covered_lines.get(relative.as_ref()) {
                    let begin = lines.partition_point(|line| *line < seed.start_line);
                    let end = lines.partition_point(|line| *line <= seed.end_line);
                    let hits = lines[begin..end].iter().take(50).collect::<Vec<_>>();
                    if !hits.is_empty() {
                        witnesses.push(json!({"symbol_id":seed.id,"path":seed.path,"lines":hits,"line_witnesses_truncated":end-begin>50,"basis":"executed_llvm_source_lines_overlap_symbol_span"}));
                    }
                }
            }
            if !witnesses.is_empty() {
                selected.push(json!({"symbol":symbol,"harness_name":t.harness_name,"witnesses":witnesses,"observed_run":{"command":t.command,"exit_code":t.exit_code},"commands":snapshot.test_commands.get(&symbol.id),"runtime_dispatch_proven":false}));
            }
        }
    }
    selected.sort_by_key(|v| v["symbol"]["id"].as_str().unwrap_or("").to_string());
    selected.dedup_by(|a, b| a["symbol"]["id"] == b["symbol"]["id"]);
    let total = selected.len();
    selected.truncate(limit);
    json!({"work":work,"max_work":budget,"work_exhausted":exhausted,"available":accepted>0,"admitted_artifacts":accepted,"items":selected,"total":total,"truncated":total>limit,"artifacts":reports,"malformed_artifacts":snapshot.runtime_coverage.rejected,"beyond_report_cap":snapshot.runtime_coverage.beyond_cap,"safe_to_skip_unlisted_tests":false,"test_discovery_complete":false,"external_dependencies_verified":false,"filesystem_freshness_checked":false,"evidence_scope":"historical per-test LLVM line observations pinned to ingested source/configuration bytes","fallback_required":exhausted||accepted==0||total==0||reports.iter().any(|r|r["status"]=="rejected")||snapshot.runtime_coverage.rejected>0||snapshot.runtime_coverage.beyond_cap>0,"fallback_reason":"missing_stale_or_incomplete_evidence_requires_full_relevant_suite; coverage never proves future absence"})
}

/// Decode LLVM counted source-segment positions for one isolated test profile.
/// External/generated files are deliberately not promoted into the pinned corpus.
pub fn llvm_lines(
    export: &Value,
    mirror: &Path,
    files: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Vec<usize>>> {
    let data = export["data"]
        .as_array()
        .ok_or_else(|| AppError::config("LLVM export missing data"))?;
    let mut output: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for unit in data {
        for file in unit["files"]
            .as_array()
            .ok_or_else(|| AppError::config("LLVM export missing files"))?
        {
            let filename = file["filename"]
                .as_str()
                .ok_or_else(|| AppError::config("LLVM export missing filename"))?;
            let path = if Path::new(filename).is_absolute() {
                PathBuf::from(filename)
            } else {
                mirror.join(filename)
            };
            let Ok(relative) = path.strip_prefix(mirror) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            if !relative.ends_with(".rs") || !files.contains_key(&relative) {
                continue;
            }
            for segment in file["segments"]
                .as_array()
                .ok_or_else(|| AppError::config("LLVM export missing segments"))?
            {
                if segment[3].as_bool() == Some(true)
                    && segment[2].as_u64().is_some_and(|n| n > 0)
                    && segment[5].as_bool() != Some(true)
                {
                    let line = segment[0]
                        .as_u64()
                        .filter(|n| *n > 0 && *n <= usize::MAX as u64)
                        .ok_or_else(|| AppError::config("invalid LLVM line"))?
                        as usize;
                    output.entry(relative.clone()).or_default().insert(line);
                }
            }
        }
    }
    Ok(output
        .into_iter()
        .map(|(p, lines)| (p, lines.into_iter().collect()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    const LIB: &str = "pub fn left()->u8{1}\npub fn right()->u8{2}\n#[test]\nfn checks_left(){assert_eq!(left(),1);}\n#[test]\nfn checks_right(){assert_eq!(right(),2);}\n";
    fn put(store: &Store, id: &str, source: &str, revision: i64, project: &str) {
        store
            .upsert_document(&crate::models::Document {
                id: id.into(),
                uri: format!("file:///{project}/{id}"),
                source_file: Some(format!("/{project}/{id}")),
                content: source.into(),
                revision,
                wing: Some(project.into()),
                ..Default::default()
            })
            .unwrap();
    }
    fn artifact() -> Artifact {
        Artifact {
            kind: "rag.rust.coverage.v1".into(),
            root: "/fixture".into(),
            files: BTreeMap::from([
                ("src/lib.rs".into(), content_hash(LIB)),
                (
                    "Cargo.toml".into(),
                    content_hash("[package]\nname='coverage'\nversion='0.1.0'\n[workspace]\n"),
                ),
            ]),
            configuration: Value::Null,
            provider: "llvm-cov".into(),
            provider_version: "test-provider".into(),
            compiler_version: "test-compiler".into(),
            tests: vec![
                TestRun {
                    path: "src/lib.rs".into(),
                    name: "checks_left".into(),
                    line: 4,
                    harness_name: "checks_left".into(),
                    command: vec![
                        "owned-test-binary".into(),
                        "--exact".into(),
                        "checks_left".into(),
                    ],
                    exit_code: 0,
                    covered_lines: BTreeMap::from([("src/lib.rs".into(), vec![1, 4])]),
                },
                TestRun {
                    path: "src/lib.rs".into(),
                    name: "checks_right".into(),
                    line: 6,
                    harness_name: "checks_right".into(),
                    command: vec![
                        "owned-test-binary".into(),
                        "--exact".into(),
                        "checks_right".into(),
                    ],
                    exit_code: 0,
                    covered_lines: BTreeMap::from([("src/lib.rs".into(), vec![2, 6])]),
                },
            ],
        }
    }
    fn fixture() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("coverage.lin")).unwrap();
        put(
            &store,
            "Cargo.toml",
            "[package]\nname='coverage'\nversion='0.1.0'\n[workspace]\n",
            1,
            "fixture",
        );
        put(&store, "src/lib.rs", LIB, 1, "fixture");
        store.index_code().unwrap();
        (dir, store)
    }
    fn query(store: &Store, name: &str) -> Value {
        CodeIndex::new(store)
            .code_affected_tests(
                &serde_json::from_value(json!({"symbols":[name],"project":"fixture"})).unwrap(),
            )
            .unwrap()
    }
    #[test]
    fn runtime_lines_select_actual_tests_and_stale_sources_fall_back() {
        let (_dir, store) = fixture();
        assert_eq!(query(&store, "left")["runtime_coverage_measured"], false);
        put(
            &store,
            "run.rust-coverage.json",
            &serde_json::to_string(&artifact()).unwrap(),
            1,
            "fixture",
        );
        let result = query(&store, "left");
        assert_eq!(result["runtime_coverage_measured"], true, "{result}");
        assert_eq!(result["runtime_coverage"]["total"], 1);
        assert_eq!(
            result["runtime_coverage"]["items"][0]["symbol"]["name"],
            "checks_left"
        );
        assert_eq!(result["safe_to_skip_unlisted_tests"], false);
        put(
            &store,
            "src/lib.rs",
            &(LIB.to_owned() + "// changed\n"),
            2,
            "fixture",
        );
        assert_eq!(query(&store, "left")["runtime_coverage_measured"], false);
        store.index_code().unwrap();
        let stale = query(&store, "left");
        assert_eq!(stale["runtime_coverage_measured"], false);
        assert_eq!(stale["runtime_coverage"]["fallback_required"], true);
    }
    /// Cap overflow used to be counted as malformed input, which mislabelled a
    /// healthy corpus and pinned `fallback_required` for the wrong reason.
    #[test]
    fn overflow_separates_malformed_from_valid_artifacts() {
        let (_dir, store) = fixture();
        let raw = serde_json::to_string(&artifact()).unwrap();
        for index in 0..=RECORD_CAP {
            put(
                &store,
                &format!("run{index}.rust-coverage.json"),
                &raw,
                1,
                "fixture",
            );
        }
        put(&store, "zzz.rust-coverage.json", "malformed", 1, "fixture");
        let coverage = query(&store, "left")["runtime_coverage"].clone();
        assert_eq!(coverage["malformed_artifacts"], 1, "{coverage}");
        assert_eq!(coverage["beyond_report_cap"], 1, "{coverage}");
        assert!(
            coverage["admitted_artifacts"].as_u64().unwrap() > 0,
            "{coverage}"
        );
        assert_eq!(coverage["fallback_required"], true, "{coverage}");
    }
    #[test]
    fn incomplete_extra_inventory_foreign_project_and_duplicate_runs_are_rejected() {
        let (_dir, store) = fixture();
        let a = artifact();
        let raw = serde_json::to_string(&a).unwrap();
        put(&store, "run.rust-coverage.json", &raw, 1, "other");
        assert_eq!(query(&store, "left")["runtime_coverage_measured"], false);
        put(&store, "run.rust-coverage.json", &raw, 2, "fixture");
        put(&store, "src/extra.rs", "pub fn extra(){}", 1, "fixture");
        store.index_code().unwrap();
        assert_eq!(query(&store, "left")["runtime_coverage_measured"], false);
        let mut wrong = a.clone();
        wrong.tests.push(wrong.tests[0].clone());
        assert!(decode(&serde_json::to_string(&wrong).unwrap()).is_err());
        wrong = a.clone();
        wrong.tests[0].exit_code = 1;
        assert!(decode(&serde_json::to_string(&wrong).unwrap()).is_err());
        wrong = a;
        wrong.tests[0]
            .covered_lines
            .insert("../escape.rs".into(), vec![1]);
        assert!(decode(&serde_json::to_string(&wrong).unwrap()).is_err());
    }
    #[test]
    fn configuration_work_and_llvm_segment_guards() {
        let (_dir, store) = fixture();
        let mut bad = artifact();
        bad.configuration = json!({"flags":["unexpected"]});
        put(
            &store,
            "run.rust-coverage.json",
            &serde_json::to_string(&bad).unwrap(),
            1,
            "fixture",
        );
        let r = query(&store, "left");
        assert_eq!(r["runtime_coverage_measured"], false);
        assert_eq!(
            r["runtime_coverage"]["artifacts"][0]["reason"],
            "configuration_mismatch"
        );
        put(
            &store,
            "run.rust-coverage.json",
            &serde_json::to_string(&artifact()).unwrap(),
            2,
            "fixture",
        );
        let r = CodeIndex::new(&store)
            .code_affected_tests(
                &serde_json::from_value(
                    json!({"symbols":["left"],"project":"fixture","max_work":1}),
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(r["runtime_coverage_measured"], false);
        assert_eq!(r["runtime_coverage"]["work_exhausted"], true);
        let export = json!({"data":[{"files":[{"filename":"/mirror/src/lib.rs","segments":[[1,1,1,true,true,false],[2,1,0,true,true,false],[3,1,9,true,true,true],[4,1,1,true,true,false]]},{"filename":"/external/sysroot.rs","segments":[[1,1,1,true,true,false]]}]}]});
        let lines = llvm_lines(&export, Path::new("/mirror"), &artifact().files).unwrap();
        assert_eq!(lines["src/lib.rs"], vec![1, 4]);
        assert_eq!(lines.len(), 1);
    }
}
