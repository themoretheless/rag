//! Versioned syntax index over ingested source documents, independent of the wiki graph.
//! Static bindings are conservative; dynamic dispatch and unresolved types remain explicit.
mod affected_tests;
mod analysis;
pub use affected_tests::AffectedTestsQuery;
pub use analysis::EntryPointsQuery;
mod c_family;
mod catalog;
mod code_read;
pub use code_read::CodeReadQuery;
pub mod corpus;
pub use catalog::{CatalogQuery, CatalogView};
mod data_flow;
pub use data_flow::DataSliceQuery;
mod dead_code;
mod dead_files;
mod documentation;
mod php_docblocks;
pub use php_docblocks::{ParameterContract, ParameterContracts, ShapeContract, ShapeField};
pub mod drift;
mod endpoints;
pub use documentation::{Documentation, DocumentationSpan};
mod csharp;
mod file_impact;
mod file_imports;
mod file_resources;
mod git_impact;
mod go;
pub mod history;
mod impact;
mod infrastructure;
mod literal_impact;
mod perl;
mod powershell;
pub use infrastructure::InfrastructureQuery;
use resolve::python_names;
mod inheritance;
mod java;
mod lua;
mod paths;
mod resource_targets;
mod ruby;
pub use git_impact::{GitImpactQuery, GitScope, git_diff_impact};
mod non_code_references;
mod php_names;
mod php_routes;
pub mod policy;
mod references;
mod symbol_nodes;
pub use symbol_nodes::{NameMatch, SymbolKind, SymbolQuery};
mod translation_keys;
pub use non_code_references::ReferenceQuery;
mod rename;
pub use rename::{RenameApply, RenameQuery};
mod repo_map;
mod routes;
pub mod runtime_coverage;
mod rust_cargo;
mod rust_cfg;
pub mod rust_compiler;
mod rust_semantics;
pub use paths::{PathDirection, PathQuery, PathRelations};
mod timings;
pub use routes::{RouteKind, RouteQuery};
pub mod status;
pub use repo_map::{RepoMapQuery, RepoMapView};
mod resolution_cache;
mod resolve;
pub use resolution_cache::IndexOptions;
mod shell;
pub mod source;
pub mod sql;
pub mod styles;
pub(crate) const INDEX_FORMAT_VERSION: u32 = 95;
use crate::{
    db::{
        Store,
        lin_engine::{LinReader, LinWriter, RecBuilder, opt_i64, opt_str, req_str},
    },
    error::{AppError, Result},
    util::content_hash,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use tree_sitter::{Node, Parser};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Symbol {
    pub id: String,
    pub document_id: String,
    pub path: String,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub signature: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation: Option<Documentation>,
    #[serde(default)]
    pub documentation_examined: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter_contracts: Option<ParameterContracts>,
    pub start_line: usize,
    pub end_line: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub revision: i64,
    pub content_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_context: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reference {
    #[serde(default)]
    pub start_byte: usize,
    pub document_id: String,
    pub path: String,
    pub name: String,
    pub expression: String,
    pub line: usize,
    pub column: usize,
    pub caller: Option<String>,
    pub is_call: bool,
    pub revision: i64,
    pub content_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_context: Option<String>,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct IndexedDocument {
    #[serde(default)]
    rust_compiler: Option<rust_compiler::Artifact>,
    #[serde(default)]
    rust_definition_positions: HashMap<usize, [usize; 2]>,
    version: u32,
    hash: String,
    revision: i64,
    path: String,
    symbols: Vec<Symbol>,
    references: Vec<Reference>,
    parse_errors: bool,
    #[serde(default)]
    bindings: Vec<resolve::Binding>,
    #[serde(default)]
    php_names: Option<php_names::Facts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    python_names: Option<python_names::Facts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data_flow: Option<data_flow::Facts>,
    #[serde(default)]
    file_imports: Vec<file_imports::Spec>,
    #[serde(default)]
    file_resources: Vec<file_resources::Spec>,
    #[serde(default)]
    resource_base_unresolved: bool,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    exports: HashMap<String, String>,
    #[serde(default)]
    bases: Vec<inheritance::BaseSpec>,
    #[serde(default)]
    routes: Vec<analysis::RouteSpec>,
    #[serde(default)]
    endpoints: Vec<endpoints::EndpointSpec>,
    #[serde(default)]
    translation_keys: Option<translation_keys::Facts>,
    #[serde(default)]
    blocked_members: HashSet<String>,
    #[serde(default)]
    test_definitions: HashSet<usize>,
    #[serde(default)]
    ignored_test_definitions: HashSet<usize>,
    #[serde(default)]
    sql: sql::SqlDocument,
    #[serde(default)]
    styles: styles::StyleDocument,
    #[serde(default)]
    policies: Vec<policy::PolicySpec>,
    #[serde(default)]
    binding_limitations: Vec<String>,
    #[serde(default)]
    go: Option<go::Facts>,
    #[serde(default)]
    java: Option<java::Facts>,
    #[serde(default)]
    c_family: Option<c_family::Facts>,
    #[serde(default)]
    shell: Option<shell::Facts>,
    #[serde(default)]
    lua: Option<lua::Facts>,
    #[serde(default)]
    ruby: Option<ruby::Facts>,
    #[serde(default)]
    csharp: Option<csharp::Facts>,
    #[serde(default)]
    perl: Option<perl::Facts>,
    #[serde(default)]
    powershell: Option<powershell::Facts>,
    #[serde(default)]
    cargo: Option<rust_cargo::Manifest>,
    #[serde(default)]
    rust_modules: Vec<rust_cargo::Module>,
    #[serde(default)]
    rust_reexports: rust_cargo::ReexportFacts,
    #[serde(default)]
    rust_semantics: rust_semantics::Facts,
    #[serde(default)]
    rust_cfg: rust_cfg::Facts,
}
#[cfg(test)]
pub(crate) use crate::testkit::StoreCodeIntelTestExt;
pub use rag_mcp_core::IndexReport;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BindingContext {
    pub owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_owner: Option<String>,
    pub candidates: Vec<String>,
    pub resolution: String,
    pub resolution_basis: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BindingContexts {
    pub kind: String,
    pub enumeration_complete: bool,
    pub truncated: bool,
    pub runtime_contexts_complete: bool,
    pub context_correlation_proven: bool,
    pub contexts: Vec<BindingContext>,
}
#[derive(Debug, Clone, Serialize)]
pub struct CallEdge {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_evidence: Option<BindingContexts>,
    pub reference: Reference,
    pub candidates: Vec<String>,
    pub resolution: String,
    pub provenance: &'static str,
    pub resolution_basis: String,
}
impl CallEdge {
    pub(super) fn has_unknown_targets(&self) -> bool {
        self.candidates.is_empty()
            || self.resolution_basis == "python_receiver_type_join_with_unknown"
    }
}
#[derive(Debug, Default, Serialize)]
pub struct CodeSnapshot {
    pub rust_compiler: serde_json::Value,
    #[serde(skip)]
    runtime_coverage: runtime_coverage::Evidence,
    #[serde(skip)]
    coverage_configurations: HashMap<String, serde_json::Value>,
    #[serde(skip)]
    test_commands: HashMap<String, Vec<serde_json::Value>>,
    #[serde(skip)]
    test_seed_aliases: HashMap<String, String>,
    pub symbols: Vec<Symbol>,
    pub references: Vec<Reference>,
    pub calls: Vec<CallEdge>,
    pub bound_references: Vec<CallEdge>,
    pub inheritance: Vec<inheritance::InheritanceEdge>,
    pub overrides: Vec<inheritance::OverrideEdge>,
    pub file_imports: Vec<file_imports::FileImportEdge>,
    pub file_resources: Vec<file_resources::ResourceEdge>,
    pub file_resource_targets: Vec<resource_targets::ResourceTarget>,
    pub resource_target_inventory_available: bool,
    pub entrypoints: Vec<analysis::EntryPoint>,
    pub sql: sql::SqlSnapshot,
    #[serde(skip)]
    data_flow: data_flow::Snapshot,
    translation_keys: translation_keys::Snapshot,
    pub styles: styles::StyleSnapshot,
    #[serde(skip)]
    policies: Vec<policy::PolicySpec>,
    #[serde(skip)]
    policy_projects: HashMap<String, Option<String>>,
    #[serde(skip)]
    document_scopes: HashMap<String, DocumentScope>,
    #[serde(skip)]
    document_fingerprints: HashMap<String, (i64, String)>,
    pub stale_documents: Vec<String>,
    pub unindexed_documents: Vec<String>,
    pub parse_errors: Vec<String>,
    pub index_revision: Option<i64>,
    pub binding_diagnostics: Vec<serde_json::Value>,
    pub cargo_targets: Vec<serde_json::Value>,
    pub rust_build_contexts: Vec<serde_json::Value>,
}
#[derive(Debug, Clone)]
struct DocumentScope {
    path: String,
    project: Option<String>,
}
fn is_sql(path: &str) -> bool {
    path.rsplit('.')
        .next()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
}
fn indexable(path: &str) -> bool {
    path.ends_with(rust_compiler::SUFFIX)
        || rust_compiler::config_input(path)
        || go::manifest(path)
        || rust_cargo::manifest(path)
        || is_sql(path)
        || is_markup(path)
        || language(path).is_some()
}
fn is_markup(path: &str) -> bool {
    matches!(
        path.rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "css" | "html" | "htm" | "vue" | "svelte"
    )
}
fn language(path: &str) -> Option<tree_sitter::Language> {
    Some(match path.rsplit('.').next()? {
        "rs" => tree_sitter_rust::LANGUAGE.into(),
        "go" => tree_sitter_go::LANGUAGE.into(),
        "java" => tree_sitter_java::LANGUAGE.into(),
        "lua" => tree_sitter_lua::LANGUAGE.into(),
        "rb" => tree_sitter_ruby::LANGUAGE.into(),
        "cs" => tree_sitter_c_sharp::LANGUAGE.into(),
        "pl" | "pm" | "t" => ts_parser_perl::LANGUAGE.into(),
        "ps1" | "psm1" | "psd1" => tree_sitter_pwsh::LANGUAGE.into(),
        "c" | "h" => tree_sitter_c::LANGUAGE.into(),
        "C" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => tree_sitter_cpp::LANGUAGE.into(),
        "sh" | "bash" => tree_sitter_bash::LANGUAGE.into(),
        "py" => tree_sitter_python::LANGUAGE.into(),
        "php" | "phtml" => tree_sitter_php::LANGUAGE_PHP.into(),
        "js" | "jsx" | "mjs" | "cjs" => tree_sitter_javascript::LANGUAGE.into(),
        "ts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
        _ => return None,
    })
}
fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}
fn definition(node: Node) -> bool {
    if node.kind() == "variable_declarator" {
        return node.child_by_field_name("value").is_some_and(|v| {
            matches!(
                v.kind(),
                "arrow_function" | "function_expression" | "generator_function"
            )
        });
    }
    matches!(
        node.kind(),
        "function_item"
            | "function_signature_item"
            | "struct_item"
            | "union_item"
            | "enum_item"
            | "trait_item"
            | "trait_declaration"
            | "mod_item"
            | "type_item"
            | "function_definition"
            | "class_definition"
            | "function_declaration"
            | "generator_function_declaration"
            | "class_declaration"
            | "method_definition"
            | "method_declaration"
            | "method_signature"
            | "interface_declaration"
            | "type_alias_declaration"
            | "type_spec"
            | "type_alias"
            | "method_elem"
            | "constructor_declaration"
            | "compact_constructor_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "annotation_type_declaration"
    )
}
fn last_identifier(node: Node) -> Option<Node> {
    // Generic type arguments and receiver expressions do not name the callee.
    for field in ["field", "attribute", "property", "name", "function"] {
        if let Some(child) = node.child_by_field_name(field) {
            if let Some(name) = last_identifier(child) {
                return Some(name);
            }
        }
    }
    if matches!(
        node.kind(),
        "identifier" | "field_identifier" | "property_identifier" | "type_identifier" | "name"
    ) {
        return Some(node);
    }
    let mut cursor = node.walk();
    let children: Vec<_> = node.named_children(&mut cursor).collect();
    children.into_iter().rev().find_map(last_identifier)
}
fn parse(id: &str, path: &str, source: &str, revision: i64) -> Result<IndexedDocument> {
    let mut out = IndexedDocument {
        rust_compiler: None,
        rust_definition_positions: HashMap::new(),
        version: INDEX_FORMAT_VERSION,
        hash: content_hash(source),
        revision,
        path: path.into(),
        symbols: vec![],
        references: vec![],
        parse_errors: false,
        bindings: vec![],
        php_names: None,
        python_names: None,
        data_flow: None,
        file_imports: vec![],
        file_resources: vec![],
        resource_base_unresolved: false,
        project: None,
        exports: HashMap::new(),
        bases: vec![],
        routes: vec![],
        endpoints: vec![],
        translation_keys: None,
        blocked_members: HashSet::new(),
        test_definitions: HashSet::new(),
        ignored_test_definitions: HashSet::new(),
        sql: sql::SqlDocument::default(),
        styles: styles::StyleDocument::default(),
        policies: vec![],
        binding_limitations: vec![],
        go: None,
        java: None,
        c_family: None,
        shell: None,
        lua: None,
        ruby: None,
        csharp: None,
        perl: None,
        powershell: None,
        cargo: None,
        rust_modules: vec![],
        rust_reexports: rust_cargo::ReexportFacts::default(),
        rust_semantics: rust_semantics::Facts::default(),
        rust_cfg: rust_cfg::Facts::default(),
    };
    if path.ends_with(rust_compiler::SUFFIX) {
        match rust_compiler::decode(source) {
            Ok(artifact) => out.rust_compiler = Some(artifact),
            Err(_) => {
                out.parse_errors = true;
                out.binding_limitations
                    .push("RUST_COMPILER_ARTIFACT_INVALID".into());
            }
        }
        return Ok(out);
    }
    if rust_compiler::config_input(path) {
        return Ok(out);
    }
    if matches!(path.rsplit('.').next(), Some("ps1" | "psm1" | "psd1")) {
        powershell::parse_source(id, source, &mut out)?;
        return Ok(out);
    }
    if matches!(path.rsplit('.').next(), Some("pl" | "pm" | "t")) {
        perl::parse_source(id, source, &mut out)?;
        return Ok(out);
    }
    if path.ends_with(".cs") {
        csharp::parse_source(id, source, &mut out)?;
        return Ok(out);
    }
    if path.ends_with(".rb") {
        ruby::parse_source(id, source, &mut out)?;
        return Ok(out);
    }
    if path.ends_with(".lua") {
        lua::parse_source(id, source, &mut out)?;
        return Ok(out);
    }
    if go::manifest(path) {
        go::parse_manifest(source, &mut out);
        return Ok(out);
    }
    if rust_cargo::manifest(path) {
        rust_cargo::parse_manifest(source, &mut out);
        return Ok(out);
    }
    if path.ends_with(".go") {
        out.go = Some(go::Facts::default());
    }
    if path.ends_with(".java") {
        out.java = Some(java::Facts::default());
    }
    if c_family::supported(path) {
        out.c_family = Some(c_family::Facts::new(path));
    }
    if matches!(path.rsplit('.').next(), Some("sh" | "bash")) {
        out.shell = Some(shell::Facts::default());
    }
    translation_keys::begin(source, &mut out);
    if is_markup(path) {
        styles::parse_markup(source, &mut out)?;
        return Ok(out);
    }
    if is_sql(path) {
        sql::parse_raw(source, &mut out);
        return Ok(out);
    }
    let mut parser = Parser::new();
    parser
        .set_language(
            &language(path).ok_or_else(|| AppError::config("unsupported source language"))?,
        )
        .map_err(|e| AppError::config(e.to_string()))?;
    let mut tree = parser
        .parse(source, None)
        .ok_or_else(|| AppError::config("source parse cancelled"))?;
    if path.ends_with(".h") && tree.root_node().has_error() {
        parser
            .set_language(&tree_sitter_cpp::LANGUAGE.into())
            .map_err(|e| AppError::config(e.to_string()))?;
        if let Some(alternate) = parser.parse(source, None) {
            if !alternate.root_node().has_error() {
                tree = alternate;
                out.c_family.as_mut().unwrap().cpp = true;
            }
        }
    }
    out.parse_errors = tree.root_node().has_error();
    if path.ends_with(".py") {
        out.python_names = Some(python_names::capture(tree.root_node(), source));
    }
    if path.ends_with(".rs") {
        rust_cargo::collect_modules(tree.root_node(), source, &mut out);
    }
    walk(
        tree.root_node(),
        source,
        id,
        &mut out,
        WalkContext {
            scope: &[],
            caller: None,
            in_call_target: false,
            depth: 0,
        },
    );
    documentation::attach(tree.root_node(), source, &mut out);
    php_names::finish(tree.root_node(), source, id, &mut out);
    if path.ends_with(".py") {
        python_names::finish(tree.root_node(), source, &mut out);
        out.data_flow = Some(data_flow::capture(
            tree.root_node(),
            source,
            id,
            &out.symbols,
        ));
    }
    if path.ends_with(".rs") {
        rust_cargo::collect_reexports(tree.root_node(), source, &mut out);
        rust_semantics::collect(tree.root_node(), source, &mut out);
        rust_cfg::collect(tree.root_node(), source, &mut out);
        out.rust_definition_positions = rust_compiler::anchors(tree.root_node(), &out.symbols);
    }
    sql::finish(source, &mut out);
    policy::finish(tree.root_node(), source, &mut out);
    // Declaration names are not usages.
    Ok(out)
}
struct WalkContext<'a> {
    scope: &'a [String],
    caller: Option<String>,
    in_call_target: bool,
    depth: usize,
}
fn walk(node: Node, source: &str, doc: &str, out: &mut IndexedDocument, context: WalkContext<'_>) {
    let WalkContext {
        scope,
        caller,
        in_call_target,
        depth,
    } = context;
    if depth >= 256 {
        // Malformed/adversarial trees must not exhaust the process stack.
        out.parse_errors = true;
        return;
    }
    if matches!(out.path.rsplit('.').next(), Some("php" | "phtml"))
        && matches!(
            node.kind(),
            "namespace_definition" | "namespace_use_declaration"
        )
        && out.binding_limitations.is_empty()
    {
        out.binding_limitations
            .push("PHP_NAMESPACE_BINDING_UNMODELED".into());
    }
    let c_owner = if out.shell.is_some() {
        shell::collect(node, source, doc, out)
    } else if out.c_family.is_some() {
        c_family::collect(node, source, doc, out)
    } else {
        None
    };
    if out.c_family.is_some() || out.shell.is_some() {
        // Language-specific declarators and namespaces are collected above.
    } else if out.java.is_some() {
        java::collect(node, source, out);
    } else if out.go.is_some() {
        go::collect(node, source, out);
    } else {
        resolve::collect(node, source, out);
    }
    file_imports::collect(node, source, out);
    inheritance::collect(node, source, out);
    if out.c_family.is_none() && out.shell.is_none() {
        analysis::collect(node, source, out);
    }
    styles::collect(node, source, out);
    let mut nested = scope.to_vec();
    let mut owner = c_owner.or(caller);
    let name_node = if out.c_family.is_none() && out.shell.is_none() && definition(node) {
        node.child_by_field_name("name")
    } else {
        None
    };
    if let Some(name) = name_node {
        let name = text(name, source).to_string();
        if out.path.ends_with(".go") && node.kind() == "method_declaration" {
            nested.push(
                go::receiver_type(node, source)
                    .unwrap_or_else(|| format!("<receiver@{}>", node.start_byte())),
            );
        }
        nested.push(name.clone());
        let id = format!("{}:{}:{}", doc, node.start_byte(), name);
        let body = node.child_by_field_name("body").or_else(|| {
            node.child_by_field_name("value")
                .and_then(|v| v.child_by_field_name("body"))
        });
        out.symbols.push(Symbol {
            build_context: None,
            documentation: None,
            documentation_examined: false,
            parameter_contracts: None,
            id: id.clone(),
            document_id: doc.into(),
            path: out.path.clone(),
            name,
            qualified_name: nested.join("::"),
            kind: node.kind().into(),
            signature: source[node.start_byte()..body.map_or(node.end_byte(), |b| b.start_byte())]
                .trim()
                .into(),
            start_line: node.start_position().row + 1,
            end_line: node.end_position().row + 1,
            start_byte: node.start_byte(),
            end_byte: node.end_byte(),
            revision: out.revision,
            content_hash: out.hash.clone(),
        });
        owner = Some(id);
    }
    if out.java.is_some() && java::anonymous_body(node) {
        nested.push(format!("<anonymous@{}>", node.start_byte()));
    }
    // Rust impl blocks provide a type scope, including methods with identical names.
    if node.kind() == "impl_item" {
        if let Some(ty) = node.child_by_field_name("type") {
            nested.push(text(ty, source).into());
        }
    }
    sql::collect(node, source, out, owner.as_deref());
    translation_keys::collect(node, source, out, owner.as_deref());
    let target = if matches!(
        node.kind(),
        "call_expression" | "call" | "new_expression" | "function_call_expression"
    ) {
        node.child_by_field_name("function")
            .or_else(|| node.child_by_field_name("constructor"))
    } else {
        None
    };
    if out.shell.is_some() {
        shell::push_references(node, source, doc, out, owner.as_deref());
    }
    if out.c_family.is_some() {
        c_family::push_new(node, source, doc, out, owner.as_deref());
    }
    if out.java.is_some() {
        java::push_call(node, source, doc, out, owner.as_deref());
    }
    if let Some(target) = target {
        if let Some(name) = if out.c_family.is_some() {
            c_family::terminal_name(target)
        } else {
            last_identifier(target)
        } {
            out.references.push(Reference {
                build_context: None,
                start_byte: node.start_byte(),
                document_id: doc.into(),
                path: out.path.clone(),
                name: text(name, source).into(),
                expression: text(target, source).into(),
                line: name.start_position().row + 1,
                column: name.start_position().column + 1,
                caller: owner.clone(),
                is_call: true,
                revision: out.revision,
                content_hash: out.hash.clone(),
            });
        }
    }
    if !in_call_target && name_node.is_none() {
        if let Some((name, expression)) = references::occurrence(node, source, out) {
            out.references.push(Reference {
                build_context: None,
                start_byte: node.start_byte(),
                document_id: doc.into(),
                path: out.path.clone(),
                name: text(name, source).into(),
                expression,
                line: name.start_position().row + 1,
                column: name.start_position().column + 1,
                caller: owner.clone(),
                is_call: false,
                revision: out.revision,
                content_hash: out.hash.clone(),
            });
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if name_node.is_some_and(|n| n.id() == child.id()) {
            continue;
        }
        walk(
            child,
            source,
            doc,
            out,
            WalkContext {
                scope: &nested,
                caller: owner.clone(),
                in_call_target: in_call_target || target.is_some_and(|n| n.id() == child.id()),
                depth: depth + 1,
            },
        );
    }
}
pub struct CodeIndex<'a> {
    pub(crate) store: &'a Store,
}

impl<'a> CodeIndex<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }
    /// Explicit rebuild of derived syntax data. Never opens or reads source paths.
    /// Source text and cached payloads are read under one database lock.
    pub fn index_code(&self) -> Result<IndexReport> {
        self.index_code_with_options(&IndexOptions::default())
    }
    pub fn index_code_with_options(&self, options: &IndexOptions) -> Result<IndexReport> {
        let started = std::time::Instant::now();
        let mut w = self.store.write()?;
        let lock_wait_ms = started.elapsed().as_secs_f64() * 1000.0;
        let body_started = std::time::Instant::now();
        let mut tx = w.begin_tx()?;
        let phase = std::time::Instant::now();
        let docs = {
            let mut raw = Vec::new();
            tx.scan_each("documents", |rec| {
                let status = opt_str(rec, "status").unwrap_or("active");
                if matches!(status, "archived" | "tombstone" | "consolidated") {
                    return Ok(true);
                }
                let id = req_str(rec, "id")?.to_string();
                let source_file_opt = opt_str(rec, "source_file").map(str::to_string);
                let path = match &source_file_opt {
                    Some(sf) => sf.clone(),
                    None => req_str(rec, "uri")?.to_string(),
                };
                let content = req_str(rec, "content")?.to_string();
                let rev = opt_i64(rec, "revision").unwrap_or(1);
                let project = opt_str(rec, "wing").map(str::to_string);
                let metadata = opt_str(rec, "metadata_json").unwrap_or("{}").to_string();
                let has_source_file = source_file_opt.is_some();
                raw.push((id, path, content, rev, project, metadata, has_source_file));
                Ok(true)
            })?;
            raw.sort_by(|a, b| a.0.cmp(&b.0));
            raw.into_iter()
                .map(|(id, path, content, rev, project, metadata, source_file)| {
                    let text = source::read(&tx, &content, &metadata)?.into_owned();
                    Ok((id, path, text, rev, project, source_file))
                })
                .collect::<Result<Vec<_>>>()?
        };
        let source_load_decode_ms = phase.elapsed().as_secs_f64() * 1000.0;
        let phase = std::time::Instant::now();
        let mut report = IndexReport::default();
        // Replace the complete corpus snapshot atomically; rollback preserves the old one on errors.
        let mut existing: HashMap<String, String> = HashMap::new();
        tx.scan_each("code_index_documents", |rec| {
            let id = req_str(rec, "id")?;
            let doc_id = opt_str(rec, "document_id").unwrap_or(id).to_string();
            let payload = req_str(rec, "payload")?.to_string();
            existing.insert(doc_id, payload);
            Ok(true)
        })?;
        let mut payloads = Vec::new();
        let mut changed = Vec::new();
        for (id, path, source, revision, project, _) in &docs {
            if !indexable(path) {
                report.unsupported += 1;
                continue;
            }
            let cached = existing.remove(id);
            let parsed = cached
                .as_deref()
                .and_then(|s| serde_json::from_str::<IndexedDocument>(s).ok())
                .filter(|d| {
                    d.version == INDEX_FORMAT_VERSION
                        && translation_keys::current(d)
                        && php_docblocks::current(d)
                        && php_names::current(d)
                        && data_flow::current(d)
                        && python_names::current(d)
                        && d.hash == content_hash(source)
                        && d.revision == *revision
                        && d.path == *path
                        && d.project == *project
                });
            let reused = parsed.is_some();
            let mut parsed = match parsed {
                Some(p) => {
                    report.unchanged += 1;
                    p
                }
                None => {
                    report.indexed += 1;
                    parse(id, path, source, *revision)?
                }
            };
            parsed.project = project.clone();
            if parsed.parse_errors {
                report.parse_errors.push(id.clone());
            }
            let payload = if reused {
                cached.unwrap()
            } else {
                serde_json::to_string(&parsed)?
            };
            if !reused {
                changed.push(payloads.len());
            }
            payloads.push((id.clone(), payload));
        }
        let cache_parse_serialize_ms = phase.elapsed().as_secs_f64() * 1000.0;
        let phase = std::time::Instant::now();
        for id in existing.keys() {
            tx.delete_by_id("code_index_documents", id)?;
        }
        for i in changed {
            let (id, payload) = &payloads[i];
            tx.upsert_by_id(
                "code_index_documents",
                id,
                RecBuilder::new()
                    .str("document_id", id)
                    .str("payload", payload)
                    .build(),
            )?;
        }
        let cache_replace_ms = phase.elapsed().as_secs_f64() * 1000.0;
        let phase = std::time::Instant::now();
        let (revision, created, resolution) =
            history::publish(&mut tx, &docs, &payloads, options.force_full_resolution)?;
        report.resolution = Some(resolution);
        let revision_publish_ms = phase.elapsed().as_secs_f64() * 1000.0;
        report.index_revision = Some(revision);
        report.revision_created = created;
        let measured = rag_mcp_core::IndexStageTimings {
            contract_version: 1,
            run_id: uuid::Uuid::new_v4().to_string(),
            lock_wait_ms,
            source_load_decode_ms,
            cache_parse_serialize_ms,
            cache_replace_ms,
            revision_publish_ms,
            transaction_body_ms: body_started.elapsed().as_secs_f64() * 1000.0,
            before_metrics_write_ms: started.elapsed().as_secs_f64() * 1000.0,
            documents_loaded: docs.len(),
            cache_hits: report.unchanged,
            cache_misses: report.indexed,
            unsupported_documents: report.unsupported,
            parse_error_documents: report.parse_errors.len(),
            commit_included: false,
            metrics_write_included: false,
            embedding_fts_included: false,
        };
        let metrics_started = std::time::Instant::now();
        timings::record(&mut tx, revision, created, &measured)?;
        let metrics_write_ms = metrics_started.elapsed().as_secs_f64() * 1000.0;
        report.stage_timings = Some(measured);
        let commit_started = std::time::Instant::now();
        tx.commit()?;
        report.completion = Some(rag_mcp_core::IndexCompletionTimings {
            contract_version: 1,
            native_total_ms: started.elapsed().as_secs_f64() * 1000.0,
            commit_ms: commit_started.elapsed().as_secs_f64() * 1000.0,
            metrics_write_ms,
            commit_included: true,
            process_lifetime_peak_rss_bytes: resolution_cache::peak_rss_bytes(),
        });
        Ok(report)
    }
    pub fn code_body(&self, q: &CodeQuery) -> Result<serde_json::Value> {
        self.code_read(&CodeReadQuery {
            selection: q.clone(),
            ..Default::default()
        })
    }

    /// Stale facts are omitted; their document IDs are explicitly reported.
    pub fn code_snapshot(&self) -> Result<CodeSnapshot> {
        self.code_snapshot_in_project(None)
    }

    /// Restrict corpus reads before decoding source blobs or cached facts.
    pub fn code_snapshot_in_project(&self, project: Option<&str>) -> Result<CodeSnapshot> {
        let r = self.store.read()?;
        snapshot_locked(&*r, project)
    }
    pub fn code_affected_tests(&self, query: &AffectedTestsQuery) -> Result<serde_json::Value> {
        let r = self.store.read()?;
        let snapshot = snapshot_locked_view(&*r, query.project.as_deref(), true)?;
        affected_tests::query(&snapshot, query)
    }
}
fn snapshot_locked(r: &impl LinReader, project: Option<&str>) -> Result<CodeSnapshot> {
    snapshot_locked_view(r, project, false)
}
fn snapshot_locked_view(
    r: &impl LinReader,
    project: Option<&str>,
    test_view: bool,
) -> Result<CodeSnapshot> {
    let index_revision = crate::analysis_tasks::latest_code_index_rev(r)?;
    let mut out = CodeSnapshot {
        index_revision,
        ..CodeSnapshot::default()
    };
    let inventory = resource_targets::inventory(r, out.index_revision)?;
    out.resource_target_inventory_available = inventory.is_some();
    let mut rev_files: HashMap<String, (String, Option<String>, i64, String)> = HashMap::new();
    if let Some(rev) = index_revision {
        if r.has_collection("code_index_revision_files") {
            for rec in r.find_by_eq("code_index_revision_files", "index_revision", rev)? {
                let doc_id = req_str(&rec, "document_id")?.to_string();
                let fpath = req_str(&rec, "path")?.to_string();
                let fproj = opt_str(&rec, "project").map(str::to_string);
                let frev = opt_i64(&rec, "document_revision").unwrap_or(1);
                let fhash = req_str(&rec, "content_hash")?.to_string();
                rev_files.insert(doc_id, (fpath, fproj, frev, fhash));
            }
        }
    }
    struct RawDoc {
        id: String,
        path: String,
        content: String,
        rev: i64,
        wing: Option<String>,
        metadata: String,
        source_file: Option<String>,
    }
    let mut raw_docs = Vec::new();
    r.scan_each("documents", |rec| {
        let status = opt_str(rec, "status").unwrap_or("active");
        if matches!(status, "archived" | "tombstone" | "consolidated") {
            return Ok(true);
        }
        let wing = opt_str(rec, "wing").map(str::to_string);
        if let Some(proj) = project {
            if wing.as_deref() != Some(proj) {
                return Ok(true);
            }
        }
        let id = req_str(rec, "id")?.to_string();
        let source_file = opt_str(rec, "source_file").map(str::to_string);
        let path = match &source_file {
            Some(sf) => sf.clone(),
            None => req_str(rec, "uri")?.to_string(),
        };
        let content = req_str(rec, "content")?.to_string();
        let rev = opt_i64(rec, "revision").unwrap_or(1);
        let metadata = opt_str(rec, "metadata_json").unwrap_or("{}").to_string();
        raw_docs.push(RawDoc {
            id,
            path,
            content,
            rev,
            wing,
            metadata,
            source_file,
        });
        Ok(true)
    })?;
    raw_docs.sort_by(|a, b| a.id.cmp(&b.id));
    let mut documents = HashMap::new();
    for doc_row in raw_docs {
        let id = doc_row.id;
        let path = doc_row.path;
        if path.ends_with(runtime_coverage::SUFFIX) {
            match runtime_coverage::decode(&doc_row.content) {
                Ok(artifact)
                    if out.runtime_coverage.records.len() < runtime_coverage::RECORD_CAP =>
                {
                    out.runtime_coverage.records.push((doc_row.wing, artifact));
                }
                Ok(_) => out.runtime_coverage.beyond_cap += 1,
                Err(_) => out.runtime_coverage.rejected += 1,
            }
            continue;
        }
        if !indexable(&path) {
            if doc_row.source_file.is_some() {
                let hash = source::read(r, &doc_row.content, &doc_row.metadata)
                    .ok()
                    .map(|v| content_hash(&v));
                let current = resource_targets::ResourceTarget {
                    document_id: id.clone(),
                    path,
                    project: doc_row.wing,
                    revision: doc_row.rev,
                    content_hash: hash,
                    published_revision: None,
                    published_hash: None,
                    state: resource_targets::TargetState::Unpublished,
                    reason: String::new(),
                };
                let published = rev_files.get(&id).map(|(fpath, fproj, frev, fhash)| {
                    resource_targets::Published {
                        path: fpath.clone(),
                        project: fproj.clone(),
                        revision: *frev,
                        hash: fhash.clone(),
                    }
                });
                out.file_resource_targets.push(resource_targets::observe(
                    current,
                    inventory.as_ref(),
                    published,
                ));
            }
            continue;
        }
        out.document_scopes.insert(
            id.clone(),
            DocumentScope {
                path: path.clone(),
                project: doc_row.wing.clone(),
            },
        );
        let source = source::read(r, &doc_row.content, &doc_row.metadata)?;
        let rev = doc_row.rev;
        let payload = if r.has_collection("code_index_documents") {
            r.get_by_id("code_index_documents", &id)?
                .map(|rec| req_str(&rec, "payload").map(str::to_string))
                .transpose()?
        } else {
            None
        };
        let Some(payload) = payload else {
            if go::manifest(&path) || rust_cargo::manifest(&path) {
                let mut boundary = parse(&id, &path, "", rev)?;
                boundary.project = doc_row.wing;
                documents.insert(id.clone(), boundary);
                out.binding_diagnostics.push(serde_json::json!({"document_id":id,"path":path,"code":if rust_cargo::manifest(&path){"RUST_MANIFEST_BOUNDARY_UNVERIFIED"}else{"GO_MANIFEST_BOUNDARY_UNVERIFIED"}}));
            }
            out.unindexed_documents.push(id);
            continue;
        };
        let cached: IndexedDocument = serde_json::from_str(&payload)?;
        if cached.version != INDEX_FORMAT_VERSION
            || !translation_keys::current(&cached)
            || !php_docblocks::current(&cached)
            || !php_names::current(&cached)
            || !data_flow::current(&cached)
            || !python_names::current(&cached)
            || cached.hash != content_hash(&source)
            || cached.path != path
            || cached.revision != rev
            || cached.project != doc_row.wing
        {
            if go::manifest(&path) || rust_cargo::manifest(&path) {
                let mut boundary = parse(&id, &path, "", rev)?;
                boundary.project = doc_row.wing;
                documents.insert(id.clone(), boundary);
                out.binding_diagnostics.push(serde_json::json!({"document_id":id,"path":path,"code":if rust_cargo::manifest(&path){"RUST_MANIFEST_BOUNDARY_UNVERIFIED"}else{"GO_MANIFEST_BOUNDARY_UNVERIFIED"}}));
            }
            out.stale_documents.push(id);
            continue;
        }
        out.document_fingerprints
            .insert(id.clone(), (rev, cached.hash.clone()));
        if cached.parse_errors {
            out.parse_errors.push(id.clone());
        }
        for limitation in &cached.binding_limitations {
            out.binding_diagnostics
                .push(serde_json::json!({"document_id":id,"path":path,"code":limitation}));
        }
        out.policies.extend(cached.policies.clone());
        out.policy_projects
            .insert(id.clone(), cached.project.clone());
        out.symbols.extend(cached.symbols.clone());
        out.references.extend(cached.references.clone());
        documents.insert(id, cached);
    }
    out.coverage_configurations = documents
        .values()
        .filter(|d| rust_cargo::manifest(&d.path))
        .map(|d| {
            let config = match rust_cargo::build_input(d) {
                Some(Ok(input)) => serde_json::to_value(input).unwrap_or(serde_json::Value::Null),
                Some(Err(_)) => serde_json::json!({"invalid":true}),
                None => serde_json::Value::Null,
            };
            (d.path.clone(), config)
        })
        .collect();
    let original_ids: HashMap<_, _> = if test_view {
        let mut normal = documents.clone();
        rust_cfg::apply(&mut normal);
        normal
            .values()
            .flat_map(|d| &d.symbols)
            .map(|s| (s.id.split('@').next().unwrap().to_string(), s.id.clone()))
            .collect()
    } else {
        HashMap::new()
    };
    if test_view {
        rust_cfg::prepare_test_view(&mut documents);
    }
    let configured = rust_cfg::apply(&mut documents);
    out.rust_build_contexts = configured.contexts;
    out.binding_diagnostics.extend(configured.diagnostics);
    out.symbols = documents.values().flat_map(|d| d.symbols.clone()).collect();
    out.references = documents
        .values()
        .flat_map(|d| d.references.clone())
        .collect();
    out.policies = documents
        .values()
        .flat_map(|d| d.policies.clone())
        .collect();
    out.symbols.sort_by(|a, b| a.id.cmp(&b.id));
    if test_view {
        out.test_seed_aliases = out
            .symbols
            .iter()
            .filter_map(|s| {
                original_ids
                    .get(s.id.split('@').next().unwrap())
                    .map(|old| (old.clone(), s.id.clone()))
            })
            .collect();
    }
    out.references.sort_by(|a, b| {
        (&a.document_id, a.start_byte, &a.expression).cmp(&(
            &b.document_id,
            b.start_byte,
            &b.expression,
        ))
    });
    out.binding_diagnostics
        .extend(shell::diagnostics(&documents));
    out.sql = sql::snapshot(&documents);
    out.data_flow = data_flow::snapshot(&documents);
    out.translation_keys = translation_keys::snapshot(&documents);
    out.styles = styles::snapshot(&documents);
    out.entrypoints = analysis::entrypoints(&out.symbols, &documents);
    out.inheritance = inheritance::edges(&out.symbols, &documents);
    out.overrides = inheritance::overrides(&out.symbols, &documents);
    out.file_imports = file_imports::edges(&documents);
    out.file_resources = file_resources::edges_with_targets(&documents, &out.file_resource_targets);
    let binding_cache = resolution_cache::previous(r, out.index_revision)?;
    out.bound_references =
        resolution_cache::resolve(&out.symbols, &documents, binding_cache.as_ref(), false)?.edges;
    out.rust_compiler = rust_compiler::apply(
        &out.symbols,
        &documents,
        &mut out.bound_references,
        test_view,
    );
    out.cargo_targets = rust_cargo::target_evidence(&documents);
    if test_view {
        out.test_commands = rust_cargo::test_commands(&out.symbols, &documents);
    }
    out.calls = out
        .bound_references
        .iter()
        .filter(|r| r.reference.is_call)
        .cloned()
        .collect();
    Ok(out)
}

#[derive(Debug, Default, Clone, Deserialize, schemars::JsonSchema)]
pub struct CodeQuery {
    /// dead_code: routines (default) or files with literal path checks.
    pub dead_code_view: Option<String>,
    /// Files view: exact project/wing; no project filter is inferred from path.
    pub dead_code_project: Option<String>,
    /// Files view: maximum candidate files checked (default 100, cap 500).
    pub dead_code_max_candidates: Option<usize>,
    /// Files view: maximum source bodies read for literal checks (default 2000, cap 100000).
    pub dead_code_max_documents: Option<usize>,
    /// Files view: decoded literal-scan bytes (default 8 MiB, cap 64 MiB); graph loading is separate.
    pub dead_code_max_bytes: Option<usize>,
    /// Exact symbol ID, qualified name, or short name. Omit to list symbols.
    pub symbol: Option<String>,
    /// Exact ingested source path. Does not read the filesystem.
    pub path: Option<String>,
    /// Exact project/wing; scopes the MCP snapshot read for callers/callees,
    /// matching the repo_map/entrypoints/trace_path/HTTP contract. Previously
    /// accepted by clients but silently dropped during deserialization.
    pub project: Option<String>,
    /// Maximum returned records, clamped to 1..500.
    pub limit: Option<usize>,
    /// Caller traversal depth for impact (1..10, default 3).
    pub depth: Option<usize>,
    /// Exact indexed path for a file impact target; no filesystem reads.
    pub impact_file: Option<String>,
    /// Exact document ID to select or disambiguate a file target.
    pub impact_document_id: Option<String>,
    /// Optional SQL table target for impact; cannot be combined with symbol.
    pub impact_table: Option<String>,
    /// Literal captured translation key target; mutually exclusive with symbol/file/table/route.
    pub impact_key: Option<String>,
    /// Exact captured URL target, without URL-to-handler runtime binding.
    pub impact_route: Option<String>,
    /// Route direct facts: all (default), registration or endpoint.
    pub impact_route_kind: Option<String>,
    /// Exact project/wing for file, table, key or URL impact; scopes the MCP snapshot.
    pub impact_project: Option<String>,
    /// Direct table uses: all (default), read or write.
    pub impact_table_mode: Option<String>,
    /// Impact relations: calls (default), references (calls and bound values/types), or all (also inheritance/member candidates).
    pub impact_relations: Option<String>,
    /// Structural slice traversal: back (default), forward or both.
    pub direction: Option<String>,
    /// Repository map character budget (128..20000, default 4000).
    pub budget_chars: Option<usize>,
    /// References: bound (default) or lexical name matches, including unresolved names.
    pub reference_mode: Option<String>,
}
impl CodeSnapshot {
    pub fn query(&self, operation: &str, q: &CodeQuery) -> serde_json::Value {
        let mut result = self.query_inner(operation, q);
        if let Some(object) = result.as_object_mut() {
            object.insert(
                "binding_diagnostics".into(),
                serde_json::json!(self.binding_diagnostics),
            );
            object.insert("index_rev".into(), serde_json::json!(self.index_revision));
            object.insert(
                "rust_build_contexts".into(),
                serde_json::json!(self.rust_build_contexts.iter().take(50).collect::<Vec<_>>()),
            );
            object.insert(
                "rust_build_contexts_total".into(),
                serde_json::json!(self.rust_build_contexts.len()),
            );
            object.insert(
                "view".into(),
                serde_json::json!("fresh_subset_of_revision_inputs"),
            );
        }
        result
    }
    fn query_inner(&self, operation: &str, q: &CodeQuery) -> serde_json::Value {
        if let Some(result) = self.analysis_query(operation, q) {
            return result;
        }
        let limit = q.limit.unwrap_or(50).clamp(1, 500);
        let selected: Vec<_> = self
            .symbols
            .iter()
            .filter(|s| {
                q.path.as_ref().is_none_or(|p| p == &s.path)
                    && q.symbol
                        .as_ref()
                        .is_none_or(|n| n == &s.name || n == &s.id || n == &s.qualified_name)
            })
            .collect();
        let ids: HashSet<_> = selected.iter().map(|s| s.id.as_str()).collect();
        if operation == "references" {
            return references::query(self, q, &selected, limit);
        }
        if operation == "inheritance" {
            let edges: Vec<_> = self
                .inheritance
                .iter()
                .filter(|e| ids.contains(e.derived.as_str()))
                .collect();
            let overrides: Vec<_> = self
                .overrides
                .iter()
                .filter(|e| {
                    ids.contains(e.derived.as_str())
                        || ids.contains(e.owner.as_str())
                        || e.candidates.iter().any(|id| ids.contains(id.as_str()))
                })
                .collect();
            return serde_json::json!({"items":edges.iter().take(limit).collect::<Vec<_>>(),"total":edges.len(),"truncated":edges.len()>limit,
                "method_relations":{"items":overrides.iter().take(limit).collect::<Vec<_>>(),"total":overrides.len(),"truncated":overrides.len()>limit,"kind":"override_candidate","semantic_override_proven":false,"supported_syntax":["Python","JavaScript","TypeScript","PHP"]},
                "stale_documents":self.stale_documents,"unindexed_documents":self.unindexed_documents,"parse_errors":self.parse_errors});
        }
        if operation == "repo_map" {
            return repo_map::query(self, &selected, q, limit, &RepoMapQuery::default());
        }
        if operation == "impact" {
            if let Some(error) = literal_impact::validate(q) {
                return serde_json::json!({"error":error,"items":[]});
            }
            if q.impact_key.is_some() || q.impact_route.is_some() {
                return literal_impact::query(self, q, limit);
            }
            if q.impact_file.is_some() || q.impact_document_id.is_some() {
                return file_impact::query(self, q, limit);
            }
            if q.impact_table.is_some() {
                return impact::table_query(self, q, limit);
            }
            return impact::query(self, q, &selected, limit);
        }
        let all: Vec<serde_json::Value> = match operation {
            "symbol" => selected
                .iter()
                .map(|s| serde_json::to_value(s).unwrap())
                .collect(),
            "callers" => self
                .calls
                .iter()
                .filter(|c| c.candidates.iter().any(|id| ids.contains(id.as_str())))
                .map(|c| serde_json::to_value(c).unwrap())
                .collect(),
            "callees" => self
                .calls
                .iter()
                .filter(|c| {
                    c.reference
                        .caller
                        .as_deref()
                        .is_some_and(|id| ids.contains(id))
                })
                .map(|c| serde_json::to_value(c).unwrap())
                .collect(),
            _ => vec![],
        };
        serde_json::json!({"items":all.iter().take(limit).collect::<Vec<_>>(), "total":all.len(), "truncated":all.len()>limit,
            "matched_symbols": selected.len(), "stale_documents":self.stale_documents,
            "unindexed_documents":self.unindexed_documents,"parse_errors":self.parse_errors,
            "resolution":"conservative_static_bindings"})
    }
}

#[cfg(test)]
pub(crate) fn test_get_code_doc_payload(store: &Store, doc_id: &str) -> String {
    let r = store.read().unwrap();
    let rec = r
        .get_by_id("code_index_documents", doc_id)
        .unwrap()
        .unwrap();
    req_str(&rec, "payload").unwrap().to_string()
}

#[cfg(test)]
pub(crate) fn test_set_code_doc_payload(store: &Store, doc_id: &str, payload: &str) {
    let mut w = store.write().unwrap();
    w.upsert_by_id(
        "code_index_documents",
        doc_id,
        RecBuilder::new()
            .str("document_id", doc_id)
            .str("payload", payload)
            .build(),
    )
    .unwrap();
}

#[cfg(test)]
pub(crate) fn test_get_rev_graph_json(store: &Store, rev_id: i64) -> String {
    let r = store.read().unwrap();
    let rec = r
        .get_by_id("code_index_revisions", &rev_id.to_string())
        .unwrap()
        .unwrap();
    req_str(&rec, "graph_json").unwrap().to_string()
}

#[cfg(test)]
pub(crate) fn test_set_rev_graph_json(store: &Store, rev_id: i64, graph_json: &str) {
    let mut w = store.write().unwrap();
    let key = rev_id.to_string();
    w.update_where(
        "code_index_revisions",
        lin::query::pred::eq("id", key.as_str()),
        RecBuilder::new().str("graph_json", graph_json).build(),
    )
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Document;
    fn doc(id: &str, path: &str, code: &str) -> Document {
        Document {
            id: id.into(),
            uri: format!("file:///{path}"),
            source_file: Some(path.into()),
            content: code.into(),
            title: path.into(),
            ..Default::default()
        }
    }
    #[test]
    fn code_index_parses_supported_languages_without_comment_calls() {
        for (path, source) in [
            (
                "a.rs",
                "fn alpha() { beta(); /* ghost(); */ let s = \"fake()\"; } fn beta() {}",
            ),
            (
                "a.py",
                "def alpha():\n    beta()\n    # ghost()\ndef beta():\n    pass\n",
            ),
            (
                "a.js",
                "function alpha() { beta(); /* ghost() */ } function beta() {}",
            ),
            (
                "a.ts",
                "function alpha(): void { beta(); } function beta(): void {}",
            ),
            (
                "a.tsx",
                "function alpha() { beta(); return <div/>; } function beta() {}",
            ),
        ] {
            let parsed = parse("d", path, source, 3).unwrap();
            assert!(!parsed.parse_errors, "{path}");
            assert_eq!(parsed.symbols.len(), 2, "{path}");
            let calls: Vec<_> = parsed.references.iter().filter(|r| r.is_call).collect();
            assert_eq!(calls.len(), 1, "{path}");
            assert_eq!(calls[0].name, "beta");
            assert_eq!(calls[0].caller, Some(parsed.symbols[0].id.clone()));
            assert!(parsed.symbols.iter().all(|s| s.revision == 3));
        }
    }
    #[test]
    fn code_index_nested_scopes_and_method_receivers() {
        let parsed = parse(
            "d",
            "x.rs",
            "struct A; impl A { fn run(&self) { self.work(); } fn work(&self) {} }",
            1,
        )
        .unwrap();
        assert!(parsed.symbols.iter().any(|s| s.qualified_name == "A::run"));
        let call = parsed.references.iter().find(|r| r.is_call).unwrap();
        assert_eq!(call.expression, "self.work");
        assert_eq!(call.name, "work");
    }
    #[test]
    fn code_index_persists_reuses_and_omits_stale_deleted_and_archived_sources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.duckdb");
        let store = Store::open(&path).unwrap();
        store
            .upsert_document(&doc(
                "a",
                "a.rs",
                "fn alpha() { beta(); external(); } fn beta() {}",
            ))
            .unwrap();
        store
            .upsert_document(&doc("b", "b.rs", "fn beta() {}"))
            .unwrap();
        assert_eq!(store.code_snapshot().unwrap().unindexed_documents.len(), 2);
        assert_eq!(store.index_code().unwrap().indexed, 2);
        assert_eq!(store.index_code().unwrap().unchanged, 2);
        let snap = store.code_snapshot().unwrap();
        assert_eq!(snap.calls[0].resolution, "resolved_static");
        assert_eq!(snap.calls[0].resolution_basis, "lexical");
        assert_eq!(snap.calls[0].candidates.len(), 1);
        assert_eq!(snap.calls[1].resolution, "unresolved");
        let q = CodeQuery {
            symbol: Some("beta".into()),
            limit: Some(1),
            ..Default::default()
        };
        assert_eq!(snap.query("symbol", &q)["truncated"], true);
        assert_eq!(snap.query("callers", &q)["total"], 1);
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.code_snapshot().unwrap().symbols.len(), 3);
        // A source mutation cannot silently return old indexed facts.
        let mut a = store.get_document("a").unwrap().unwrap();
        a.content = "fn replacement() {}".into();
        store.upsert_document(&a).unwrap();
        let snap = store.code_snapshot().unwrap();
        assert_eq!(snap.stale_documents, vec!["a"]);
        assert!(snap.calls.is_empty());
        store.delete_document("b").unwrap();
        store.index_code().unwrap();
        assert_eq!(
            store.code_snapshot().unwrap().symbols[0].name,
            "replacement"
        );
        let mut a = store.get_document("a").unwrap().unwrap();
        a.status = "archived".into();
        store.upsert_document(&a).unwrap();
        assert!(store.code_snapshot().unwrap().symbols.is_empty());
    }
    #[test]
    fn code_index_arrows_generics_and_call_target_arguments() {
        let parsed = parse(
            "d",
            "x.ts",
            "const arrow = () => helper<string>(); function helper<T>() {}",
            1,
        )
        .unwrap();
        assert!(!parsed.parse_errors);
        assert!(parsed.symbols.iter().any(|s| s.name == "arrow"));
        let call = parsed.references.iter().find(|r| r.is_call).unwrap();
        assert_eq!(call.name, "helper");
        assert!(call.caller.as_ref().unwrap().ends_with(":arrow"));
        let parsed = parse(
            "d",
            "x.rs",
            "fn run() { helper::<String>(); } fn helper<T>() {}",
            1,
        )
        .unwrap();
        assert_eq!(
            parsed.references.iter().find(|r| r.is_call).unwrap().name,
            "helper"
        );
    }
    #[test]
    fn code_index_body_map_and_impact_are_bounded_and_honest() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("code.duckdb")).unwrap();
        store
            .upsert_document(&doc(
                "a",
                "a.rs",
                "fn a() { b(); } fn b() { c(); } fn c() { a(); }",
            ))
            .unwrap();
        store
            .upsert_document(&doc("other", "other.rs", "fn c() {}"))
            .unwrap();
        store.index_code().unwrap();
        let snapshot = store.code_snapshot().unwrap();
        let q = CodeQuery {
            symbol: Some("c".into()),
            path: Some("a.rs".into()),
            ..Default::default()
        };
        let body = store.code_body(&q).unwrap();
        assert_eq!(body["code"], "fn c() { a(); }");
        let mut q = CodeQuery {
            symbol: Some("c".into()),
            ..Default::default()
        };
        assert_eq!(store.code_body(&q).unwrap()["ambiguous"], true);
        assert!(store.code_body(&CodeQuery::default()).is_err());
        q.path = Some("a.rs".into());
        let impact = snapshot.query("impact", &q);
        assert_eq!(impact["items"].as_array().unwrap().len(), 2);
        assert_eq!(impact["depth_limited"], false);
        q.depth = Some(1);
        assert_eq!(snapshot.query("impact", &q)["depth_limited"], true);
        q.depth = Some(10);
        q.limit = Some(1);
        assert_eq!(snapshot.query("impact", &q)["truncated"], true);
        let map = snapshot.query(
            "repo_map",
            &CodeQuery {
                budget_chars: Some(128),
                limit: Some(1),
                ..Default::default()
            },
        );
        assert!(map["map"].as_str().unwrap().chars().count() <= 128);
        assert_eq!(map["truncated"], true);
        // Different symbols called c are never silently chosen by code reads.
        assert!(body["symbol"]["content_hash"].is_string());
    }
    #[test]
    fn code_index_import_aliases_and_typed_receivers() {
        for (main_path, main, lib_path, library) in [
            (
                "/p/src/main.rs",
                "use crate::a::{go as run, Worker}; fn main(worker: Worker) { run(); worker.work(); }",
                "/p/src/a.rs",
                "pub fn go() {} pub struct Worker; impl Worker { pub fn work(&self) {} }",
            ),
            (
                "/p/main.ts",
                "import { go as run, Worker } from './a'; function main(worker: Worker) { run(); worker.work(); }",
                "/p/a.ts",
                "export function go() {} export class Worker { work() {} }",
            ),
            (
                "/p/main.py",
                "from a import go as run, Worker\ndef main(worker: Worker):\n    run()\n    worker.work()\n",
                "/p/a.py",
                "def go():\n    pass\nclass Worker:\n    def work(self):\n        pass\n",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::open(&dir.path().join("code.duckdb")).unwrap();
            store
                .upsert_document(&doc("main", main_path, main))
                .unwrap();
            store
                .upsert_document(&doc("lib", lib_path, library))
                .unwrap();
            store
                .upsert_document(&doc(
                    "decoy",
                    "/other/decoy.rs",
                    "fn go() {} struct Worker; impl Worker { fn work() {} }",
                ))
                .unwrap();
            store.index_code().unwrap();
            let snapshot = store.code_snapshot().unwrap();
            let calls: Vec<_> = snapshot
                .calls
                .iter()
                .filter(|c| c.reference.document_id == "main")
                .collect();
            assert_eq!(calls.len(), 2, "{main_path}: {snapshot:?}");
            for call in calls {
                assert_eq!(call.resolution, "resolved_static", "{main_path}: {call:?}");
                assert_eq!(call.candidates.len(), 1);
                assert!(
                    call.candidates[0].starts_with("lib:"),
                    "{main_path}: {call:?}"
                );
            }
        }
    }
    #[test]
    fn code_index_shadowed_unknown_receivers_do_not_match_unrelated_methods() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("code.duckdb")).unwrap();
        store
            .upsert_document(&doc(
                "main",
                "/p/main.ts",
                "import {go} from './a'; function main(go, obj) { go(); obj.work(); }",
            ))
            .unwrap();
        store
            .upsert_document(&doc(
                "lib",
                "/p/a.ts",
                "export function go() {} export class Worker { work() {} }",
            ))
            .unwrap();
        store.index_code().unwrap();
        for c in store.code_snapshot().unwrap().calls {
            assert!(c.candidates.is_empty(), "{c:?}");
        }
    }
    #[test]
    fn code_index_namespace_default_exports_self_and_type_aliases() {
        for (main_path, main, lib_path, library) in [
            (
                "/p/main.ts",
                "import Default, { go as run } from './a'; import * as api from './a'; type Alias = Default; function main(w: Alias) { run(); api.go(); w.work(); }",
                "/p/a.ts",
                "export default class Worker { work() {} } export function go() {}",
            ),
            (
                "/p/main.js",
                "import Worker from './a'; import * as api from './a'; const arrow=() => api.go(); function main() { const w=new Worker(); w.work(); arrow(); }",
                "/p/a.js",
                "class Worker { work() {} } export {Worker as default}; export function go() {}",
            ),
            (
                "/p/main.py",
                "import a as api\ndef main():\n    w=api.Worker()\n    w.work()\n    api.go()\nclass Local:\n    def main(self):\n        self.work()\n    def work(self):\n        pass\n",
                "/p/a.py",
                "def go():\n    pass\nclass Worker:\n    def work(self):\n        pass\n",
            ),
            (
                "/p/src/sub/main.rs",
                "use crate::a as api; use crate::a::Worker; type Alias = Worker; fn main(w: Alias) { api::go(); w.work(); }",
                "/p/src/a.rs",
                "pub fn go() {} pub struct Worker; impl Worker { pub fn work(&self) {} }",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::open(&dir.path().join("code.duckdb")).unwrap();
            store
                .upsert_document(&doc("main", main_path, main))
                .unwrap();
            store
                .upsert_document(&doc("lib", lib_path, library))
                .unwrap();
            store.index_code().unwrap();
            let snap = store.code_snapshot().unwrap();
            assert!(snap.parse_errors.is_empty(), "{main_path}: {snap:?}");
            for c in &snap.calls {
                assert_eq!(c.resolution, "resolved_static", "{main_path}: {c:?}");
                assert_eq!(c.candidates.len(), 1);
            }
            assert!(!snap.calls.is_empty());
        }
    }
    #[test]
    fn code_index_rust_inline_modules_and_super_imports() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("code.duckdb")).unwrap();
        store
            .upsert_document(&doc(
                "root",
                "/p/src/lib.rs",
                "pub mod inline { pub fn run() {} } pub fn root() {}",
            ))
            .unwrap();
        store.upsert_document(&doc("caller","/p/src/child.rs","use crate::inline::run as alias; use super::root; fn caller() { alias(); root(); }" )).unwrap();
        store.index_code().unwrap();
        for c in store.code_snapshot().unwrap().calls {
            assert_eq!(c.resolution, "resolved_static", "{c:?}");
            assert!(c.candidates[0].starts_with("root:"));
        }
    }
    #[test]
    fn code_index_external_imports_and_bare_methods_do_not_gain_false_edges() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("code.duckdb")).unwrap();
        store.upsert_document(&doc("main","/p/main.ts","import { go } from 'external'; import {hidden} from './a'; class Local { run() { work(); go(); hidden(); this.inner.work(); } work() {} } function shadowed() { hidden(); const hidden=()=>{}; } function nested(w: Local) { w.inner.work(); }" )).unwrap();
        store
            .upsert_document(&doc(
                "lib",
                "/p/a.ts",
                "export function go() {} function hidden() {}",
            ))
            .unwrap();
        store.index_code().unwrap();
        for c in store.code_snapshot().unwrap().calls {
            assert!(c.candidates.is_empty(), "{c:?}");
        }
    }
    #[test]
    fn code_index_invalidates_older_payloads_and_project_scope_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("code.duckdb")).unwrap();
        let mut main = doc(
            "main",
            "/p/main.py",
            "from a import go\ndef main():\n    go()\n",
        );
        main.wing = Some("one".into());
        let mut lib = doc("lib", "/p/a.py", "def go():\n    pass\n");
        lib.wing = Some("two".into());
        store.upsert_document(&main).unwrap();
        store.upsert_document(&lib).unwrap();
        store.index_code().unwrap();
        assert!(
            store.code_snapshot().unwrap().calls[0]
                .candidates
                .is_empty()
        );
        // Cache format changes force a parse even when content is unchanged.
        {
            let payload: String = {
                let r = store.read().unwrap();
                let rec = r
                    .get_by_id("code_index_documents", "main")
                    .unwrap()
                    .unwrap();
                req_str(&rec, "payload").unwrap().to_string()
            };
            let mut payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
            payload["version"] = serde_json::json!(1);
            let mut w = store.write().unwrap();
            w.upsert_by_id(
                "code_index_documents",
                "main",
                RecBuilder::new()
                    .str("document_id", "main")
                    .str("payload", payload.to_string())
                    .build(),
            )
            .unwrap();
        }
        assert_eq!(store.code_snapshot().unwrap().stale_documents, vec!["main"]);
        assert_eq!(store.index_code().unwrap().indexed, 1);
        let mut lib = store.get_document("lib").unwrap().unwrap();
        lib.wing = Some("one".into());
        store.upsert_document(&lib).unwrap();
        store.index_code().unwrap();
        assert_eq!(
            store.code_snapshot().unwrap().calls[0].resolution,
            "resolved_static"
        );
    }
    #[test]
    fn code_index_reports_parse_errors_and_has_source_evidence() {
        let parsed = parse(
            "d",
            "a.rs",
            "// Привет\nfn alpha() { missing(); }\nfn broken(",
            4,
        )
        .unwrap();
        assert!(parsed.parse_errors);
        let call = parsed.references.iter().find(|r| r.is_call).unwrap();
        assert_eq!(call.line, 2);
        assert!(!call.content_hash.is_empty());
        let symbol = parsed.symbols.iter().find(|s| s.name == "alpha").unwrap();
        assert_eq!(symbol.start_line, 2);
        assert_eq!(symbol.signature, "fn alpha()");
    }
    #[test]
    fn resolve_and_imports_do_not_panic_on_malformed_or_deeply_nested_code() {
        let rust_comment_braces = parse("r1", "a.rs", "use /* } */ foo /* { */;", 1).unwrap();
        assert!(rust_comment_braces.path.ends_with("a.rs"));
        let rust_unmatched = parse("r2", "b.rs", "use a}b{c;", 1).unwrap();
        assert!(rust_unmatched.path.ends_with("b.rs"));
        let deep = format!("use {}foo{};", "{".repeat(1000), "}".repeat(1000));
        let rust_deep = parse("r3", "c.rs", &deep, 1).unwrap();
        assert!(rust_deep.path.ends_with("c.rs"));
        let ts_comment_braces =
            parse("t1", "d.ts", "import /* } */ x /* { */ from \"m\";", 1).unwrap();
        assert!(ts_comment_braces.path.ends_with("d.ts"));
        let ts_utf8_unterminated = parse("t2", "e.ts", "import x from \"é", 1).unwrap();
        assert!(ts_utf8_unterminated.path.ends_with("e.ts"));
    }
    #[test]
    fn corrupt_rust_compiler_artifact_marks_parse_errors_without_aborting_index() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("corrupt-compiler.lin")).unwrap();
        store
            .upsert_document(&doc("rs", "/p/lib.rs", "pub fn ok() {}"))
            .unwrap();
        store
            .upsert_document(&doc(
                "bad",
                "/p/out.rust-semantics.json",
                "{\"not\":\"valid-contract\"}",
            ))
            .unwrap();
        let report = store.index_code().unwrap();
        assert_eq!(report.indexed, 2);
        let parsed = store.code_snapshot().unwrap();
        assert!(parsed.symbols.iter().any(|s| s.name == "ok"));
    }
}
