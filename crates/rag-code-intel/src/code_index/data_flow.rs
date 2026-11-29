//! Source-bound Python value-dependency candidates; no runtime/whole-program proof.
use super::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
mod arguments;
mod capture;
mod diff;
pub(super) use diff::compare;
mod query;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct NodeFact {
    id: String,
    function: String,
    start_byte: usize,
    end_byte: usize,
    line: usize,
    end_line: usize,
    kind: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    flow_context: Vec<String>,
    name: Option<String>,
    #[serde(default)]
    binding_name: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct FlowEdge {
    source: String,
    target: String,
    kind: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Call {
    #[serde(default)]
    binding_qualified: bool,
    start_byte: usize,
    expression: String,
    arguments: Vec<String>,
    #[serde(default)]
    argument_names: Option<Vec<Option<String>>>,
    #[serde(default)]
    argument_modes: Option<Vec<ArgumentMode>>,
    result: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ArgumentMode {
    Value,
    Star,
    KwStar,
}
// Charge keyword lookup separately from graph-edge creation; legacy positional
// captures retain their original zero-lookup path and serialized shape.
fn argument_binding_work(call: &Call, target: &Function) -> usize {
    if target.parameter_bindings.is_some() {
        return target
            .nodes
            .len()
            .saturating_add(target.parameters.len())
            .saturating_add(call.arguments.len());
    }
    if call.argument_names.as_ref().is_none_or(Vec::is_empty) {
        0
    } else {
        target
            .nodes
            .len()
            .saturating_add(target.parameters.len())
            .saturating_add(call.arguments.len())
    }
}
fn bind_legacy_arguments<'a>(
    call: &'a Call,
    target: &'a Function,
) -> Option<Vec<(&'a String, &'a String)>> {
    if call.arguments.len() > 256 || target.parameters.len() > 256 {
        return None;
    }
    if call.arguments.len() != target.parameters.len() {
        return None;
    }
    if call.argument_names.as_ref().is_none_or(Vec::is_empty) {
        return Some(call.arguments.iter().zip(&target.parameters).collect());
    }
    let argument_names = call.argument_names.as_ref()?;
    if argument_names.len() != call.arguments.len() {
        return None;
    }
    let nodes: BTreeMap<_, _> = target
        .nodes
        .iter()
        .filter(|n| n.kind == "parameter")
        .map(|n| (&n.id, n))
        .collect();
    let mut named = BTreeMap::new();
    for id in &target.parameters {
        let n = nodes.get(id)?;
        let name = n.binding_name.as_ref()?;
        if named.insert(name.as_str(), id).is_some() {
            return None;
        }
    }
    let mut used = BTreeSet::new();
    let mut keyword_seen = false;
    let mut pairs = Vec::new();
    for (position, (argument, name)) in call.arguments.iter().zip(argument_names).enumerate() {
        let parameter = if let Some(name) = name {
            keyword_seen = true;
            *named.get(name.as_str())?
        } else {
            if keyword_seen {
                return None;
            }
            target.parameters.get(position)?
        };
        if !used.insert(parameter) {
            return None;
        }
        pairs.push((argument, parameter));
    }
    Some(pairs)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ParameterKind {
    PositionalOnly,
    PositionalOrKeyword,
    KeywordOnly,
    VarArgs,
    VarKwargs,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ParameterBinding {
    parameter: String,
    kind: ParameterKind,
    default: Option<String>,
    empty_pack: Option<String>,
}
fn bind_arguments<'a>(
    call: &'a Call,
    target: &'a Function,
) -> Option<Vec<(&'a String, &'a String, &'static str)>> {
    if target.parameter_bindings.is_some() {
        arguments::bind(call, target)
    } else {
        bind_legacy_arguments(call, target).map(|pairs| {
            pairs
                .into_iter()
                .map(|(a, b)| (a, b, "call_argument"))
                .collect()
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Function {
    #[serde(default)]
    target_binding_qualified: bool,
    symbol: String,
    qualified: bool,
    reason: Option<String>,
    parameters: Vec<String>,
    #[serde(default)]
    parameter_bindings: Option<Vec<ParameterBinding>>,
    returns: Vec<String>,
    nodes: Vec<NodeFact>,
    edges: Vec<FlowEdge>,
    calls: Vec<Call>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Facts {
    format: u32,
    complete: bool,
    functions: Vec<Function>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DocumentFacts {
    document_id: String,
    path: String,
    project: Option<String>,
    revision: i64,
    content_hash: String,
    facts: Facts,
}
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Snapshot {
    documents: Vec<DocumentFacts>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DataSliceQuery {
    /// Unique exact function ID, qualified name or short name.
    pub symbol: String,
    pub project: Option<String>,
    pub path: Option<String>,
    /// Optional local definition/parameter name; multiple writes require start_byte.
    pub variable: Option<String>,
    /// Exact UTF-8 byte start of the selected definition token.
    pub start_byte: Option<usize>,
    /// back (default), forward or both. Defaults seed returns/back, parameters/forward.
    pub direction: Option<String>,
    pub depth: Option<usize>,
    pub limit: Option<usize>,
    pub max_work: Option<usize>,
}
fn binding_name(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    name.nfkc().collect()
}
pub(super) fn current(doc: &IndexedDocument) -> bool {
    !doc.path.ends_with(".py")
        || doc.data_flow.as_ref().is_some_and(|f| {
            f.format == 10
                && f.functions.iter().all(|function| {
                    function
                        .parameter_bindings
                        .as_ref()
                        .is_some_and(|p| p.len() == function.parameters.len())
                        && function.calls.iter().all(|call| {
                            call.argument_names.is_some()
                                && call
                                    .argument_modes
                                    .as_ref()
                                    .is_some_and(|m| m.len() == call.arguments.len())
                        })
                })
        })
}
pub(super) fn capture(root: Node, source: &str, id: &str, symbols: &[Symbol]) -> Facts {
    capture::capture(root, source, id, symbols)
}
pub(super) fn snapshot(docs: &HashMap<String, IndexedDocument>) -> Snapshot {
    let mut documents: Vec<_> = docs
        .iter()
        .filter(|(_, d)| !d.parse_errors)
        .filter_map(|(id, d)| {
            d.data_flow
                .as_ref()
                .filter(|f| f.format == 10)
                .map(|facts| DocumentFacts {
                    document_id: id.clone(),
                    path: d.path.clone(),
                    project: d.project.clone(),
                    revision: d.revision,
                    content_hash: d.hash.clone(),
                    facts: facts.clone(),
                })
        })
        .collect();
    documents.sort_by(|a, b| a.document_id.cmp(&b.document_id));
    Snapshot { documents }
}
impl<'a> CodeIndex<'a> {
    pub fn code_data_slice(&self, q: &DataSliceQuery) -> Result<Value> {
        if q.start_byte.is_some() && q.variable.is_none() {
            return Err(AppError::config("start_byte requires variable"));
        }
        if q.symbol.is_empty()
            || !matches!(
                q.direction.as_deref().unwrap_or("back"),
                "back" | "forward" | "both"
            )
        {
            return Err(AppError::config(
                "symbol is required; direction must be back, forward or both",
            ));
        }
        let r = self.store.read()?;
        let snapshot = super::snapshot_locked(&*r, q.project.as_deref())?;
        Ok(query::query(&snapshot, q))
    }
}

#[cfg(test)]
mod except_tests;
#[cfg(test)]
mod finally_tests;
#[cfg(test)]
mod tests;
