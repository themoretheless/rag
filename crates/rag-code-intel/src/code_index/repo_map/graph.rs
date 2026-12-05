//! Source-backed call maps. Components are structural, never inferred runtime subsystems.
use super::{RepoMapQuery, RepoMapView};
use crate::code_index::{CallEdge, CodeSnapshot, Symbol};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

fn charge(work: &mut usize, budget: usize) -> bool {
    if *work >= budget {
        return false;
    }
    *work += 1;
    true
}
fn project<'a>(snapshot: &'a CodeSnapshot, symbol: &Symbol) -> Option<&'a str> {
    snapshot
        .document_scopes
        .get(&symbol.document_id)
        .and_then(|d| d.project.as_deref())
}
fn uncertain(edge: &CallEdge) -> bool {
    edge.resolution != "resolved_static"
        || edge.candidates.len() != 1
        || edge.has_unknown_targets()
        || edge.context_evidence.as_ref().is_some_and(|c| {
            !c.enumeration_complete
                || c.truncated
                || c.contexts
                    .iter()
                    .any(|c| c.resolution != "resolved_static" || c.candidates.len() != 1)
        })
}
fn node(snapshot: &CodeSnapshot, s: &Symbol) -> Value {
    json!({"id":s.id,"document_id":s.document_id,"project":project(snapshot,s),"path":s.path,
        "name":s.name,"qualified_name":s.qualified_name,"kind":s.kind,"start_line":s.start_line,
        "end_line":s.end_line,"start_byte":s.start_byte,"end_byte":s.end_byte,"revision":s.revision,
        "content_hash":s.content_hash,"build_context":s.build_context})
}
struct Link<'a> {
    source: &'a str,
    target: &'a str,
    edge: &'a CallEdge,
    ambiguous: bool,
}

pub(super) fn query(snapshot: &CodeSnapshot, q: &RepoMapQuery) -> Value {
    let view = q.view.unwrap_or_default();
    let limit = q.selection.limit.unwrap_or(100).clamp(1, 500);
    let depth = q.max_depth.unwrap_or(6).clamp(1, 20);
    let budget = q.max_work.unwrap_or(20000).clamp(1, 200000);
    let edge_limit = 2000;
    let invalid: BTreeSet<_> = snapshot
        .stale_documents
        .iter()
        .chain(&snapshot.unindexed_documents)
        .chain(&snapshot.parse_errors)
        .map(String::as_str)
        .collect();
    let scoped = |id: &str| {
        snapshot
            .document_scopes
            .get(id)
            .is_some_and(|d| q.includes(snapshot, id, &d.path))
    };
    let diagnostics = |ids: &[String]| {
        ids.iter()
            .filter(|id| scoped(id))
            .cloned()
            .collect::<Vec<_>>()
    };
    let stale = diagnostics(&snapshot.stale_documents);
    let unindexed = diagnostics(&snapshot.unindexed_documents);
    let errors = diagnostics(&snapshot.parse_errors);
    let source_complete = stale.is_empty() && unindexed.is_empty() && errors.is_empty();
    let mut report = json!({"contract_version":1,"status":"graph","view":match view {
        RepoMapView::Execution=>"execution",RepoMapView::Subsystems=>"subsystems",RepoMapView::Outline=>"outline"},
        "index_rev":snapshot.index_revision,"project":q.project,"path_prefix":q.path_prefix,
        "nodes":[],"edges":[],"components":[],"seeds":[],"seed_candidates":[],"seed_candidates_total":0,
        "limits":{"nodes":limit,"edges":edge_limit,"depth":depth,"work":budget},"work":0,
        "work_exhausted":false,"nodes_truncated":false,"edges_truncated":false,"depth_limit_reached":false,
        "runtime_execution_proven":false,"architecture_verified":false,"absence_proven":false});
    report.as_object_mut().unwrap().extend(json!({"filesystem_checked":false,"snapshot_view":"fresh_subset_of_revision_inputs",
        "seed_direction":if matches!(view,RepoMapView::Subsystems){"both"}else{"forward"},
        "outline_text_budgets_applicable":false,
        "edge_semantics":"captured_call_target_candidates","component_algorithm":"weakly_connected_returned_call_graph",
        "components_complete":false,"components_truncated":false,"include_ambiguous":q.include_ambiguous.unwrap_or(false),
        "stale_documents":stale.iter().take(50).collect::<Vec<_>>(),"stale_documents_total":stale.len(),
        "unindexed_documents":unindexed.iter().take(50).collect::<Vec<_>>(),"unindexed_documents_total":unindexed.len(),
        "parse_errors":errors.iter().take(50).collect::<Vec<_>>(),"parse_errors_total":errors.len(),
        "diagnostics_truncated":stale.len()>50||unindexed.len()>50||errors.len()>50,"unknown_calls_examined":0,"ambiguous_calls_excluded":0,
        "boundary_targets_excluded":0,"invalid_source_calls_excluded":0,"ownerless_calls_excluded":0,
        "budget_scope":"symbol_and_call_candidate_inspection_then_traversal; snapshot_loading_and_sorting_excluded",
        "limitations":["static candidates only; call order, branch feasibility and runtime dispatch are not proven",
          "weak components are graph structure, not verified architectural or semantic communities",
          "unknown targets and incomplete capture prevent absence and exhaustive flow claims",
          "node limits and edge/work/depth limits can split components; no source bodies are returned"]}).as_object().unwrap().clone());
    let mut symbols: Vec<_> = snapshot
        .symbols
        .iter()
        .filter(|s| q.includes(snapshot, &s.document_id, &s.path))
        .filter(|s| {
            q.selection.symbol.is_some() || q.selection.path.as_ref().is_none_or(|p| p == &s.path)
        })
        .filter(|s| !invalid.contains(s.document_id.as_str()))
        .collect();
    symbols.sort_by(|a, b| {
        (project(snapshot, a), &a.path, a.start_byte, &a.id).cmp(&(
            project(snapshot, b),
            &b.path,
            b.start_byte,
            &b.id,
        ))
    });
    let mut work = 0;
    let mut known = BTreeMap::new();
    for symbol in &symbols {
        if !charge(&mut work, budget) {
            break;
        }
        known.insert(symbol.id.as_str(), *symbol);
    }
    let inventory_complete = known.len() == symbols.len();
    let mut seeds = Vec::new();
    if let Some(selector) = &q.selection.symbol {
        let mut matches: Vec<_> = known
            .values()
            .filter(|s| {
                q.selection.path.as_ref().is_none_or(|p| p == &s.path)
                    && (s.id == *selector || s.name == *selector || s.qualified_name == *selector)
            })
            .copied()
            .collect();
        if matches.iter().any(|s| s.id == *selector) {
            matches.retain(|s| s.id == *selector);
        }
        report["seed_candidates"] = matches
            .iter()
            .take(50)
            .map(|s| node(snapshot, s))
            .collect::<Vec<_>>()
            .into();
        report["seed_candidates_total"] = matches.len().into();
        if !inventory_complete || matches.len() != 1 {
            report["status"] = if !inventory_complete {
                "work_limit_reached"
            } else if matches.is_empty() {
                "seed_unavailable"
            } else {
                "ambiguous_seed"
            }
            .into();
            report["work"] = work.into();
            report["work_exhausted"] = (!inventory_complete).into();
            return report;
        }
        seeds.push(matches[0].id.as_str());
    }
    let mut calls: Vec<_> = snapshot.calls.iter().collect();
    calls.sort_by(|a, b| {
        (
            &a.reference.path,
            a.reference.start_byte,
            &a.reference.document_id,
            &a.reference.caller,
        )
            .cmp(&(
                &b.reference.path,
                b.reference.start_byte,
                &b.reference.document_id,
                &b.reference.caller,
            ))
    });
    let mut links = Vec::new();
    let mut edge_scan_complete = inventory_complete;
    let mut unknown = 0;
    let mut ambiguous_excluded = 0;
    let mut boundary = 0;
    let mut invalid_calls = 0;
    let mut ownerless = 0;
    'calls: for edge in calls {
        if !edge.reference.is_call
            || !q.includes(snapshot, &edge.reference.document_id, &edge.reference.path)
        {
            continue;
        }
        if !charge(&mut work, budget) {
            edge_scan_complete = false;
            break;
        }
        if invalid.contains(edge.reference.document_id.as_str()) {
            invalid_calls += 1;
            continue;
        }
        let Some(caller) = edge
            .reference
            .caller
            .as_deref()
            .and_then(|id| known.get(id))
        else {
            ownerless += 1;
            continue;
        };
        if caller.document_id != edge.reference.document_id
            || caller.path != edge.reference.path
            || caller.revision != edge.reference.revision
            || caller.content_hash != edge.reference.content_hash
        {
            invalid_calls += 1;
            continue;
        }
        if edge.has_unknown_targets() {
            unknown += 1;
        }
        let ambiguous = uncertain(edge);
        if ambiguous && !q.include_ambiguous.unwrap_or(false) {
            ambiguous_excluded += 1;
            continue;
        }
        let targets: BTreeSet<_> = edge.candidates.iter().map(String::as_str).collect();
        for target in targets {
            if !charge(&mut work, budget) {
                edge_scan_complete = false;
                break 'calls;
            }
            let Some(target_symbol) = known.get(target) else {
                boundary += 1;
                continue;
            };
            if project(snapshot, caller) != project(snapshot, target_symbol) {
                boundary += 1;
                continue;
            }
            links.push(Link {
                source: &caller.id,
                target,
                edge,
                ambiguous,
            });
        }
    }
    let mut included = BTreeSet::new();
    let mut depth_limited = false;
    let mut nodes_truncated = false;
    let mut walk_complete = true;
    if seeds.is_empty() {
        for symbol in &symbols {
            if !known.contains_key(symbol.id.as_str()) {
                continue;
            }
            if included.len() == limit {
                nodes_truncated = true;
                break;
            }
            included.insert(symbol.id.as_str());
        }
    } else {
        let mut adjacency: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for link in &links {
            adjacency.entry(link.source).or_default().push(link.target);
            if matches!(view, RepoMapView::Subsystems) {
                adjacency.entry(link.target).or_default().push(link.source);
            }
        }
        let mut pending: VecDeque<_> = seeds.iter().map(|s| (*s, 0)).collect();
        included.extend(seeds.iter().copied());
        while let Some((current, level)) = pending.pop_front() {
            for next in adjacency.get(current).into_iter().flatten() {
                if !charge(&mut work, budget) {
                    walk_complete = false;
                    pending.clear();
                    break;
                }
                if included.contains(next) {
                    continue;
                }
                if level == depth {
                    depth_limited = true;
                    continue;
                }
                if included.len() == limit {
                    nodes_truncated = true;
                    continue;
                }
                included.insert(*next);
                pending.push_back((*next, level + 1));
            }
        }
    }
    let retained: Vec<_> = links
        .iter()
        .filter(|l| included.contains(l.source) && included.contains(l.target))
        .collect();
    let edges_truncated = retained.len() > edge_limit;
    let emitted:Vec<_>=retained.iter().take(edge_limit).map(|l| {
        let id=crate::util::content_hash(&serde_json::to_string(&(l.source,l.target,&l.edge.reference,&l.edge.context_evidence,l.edge.provenance,&l.edge.resolution_basis)).unwrap());
        json!({"id":id,"source":l.source,"target":l.target,"ambiguous":l.ambiguous,
            "reference":l.edge.reference,"provenance":l.edge.provenance,"resolution_basis":l.edge.resolution_basis,
            "context_evidence":l.edge.context_evidence})}).collect();
    let mut components = Vec::new();
    let mut components_truncated = false;
    if matches!(view, RepoMapView::Subsystems) {
        let mut neighbors: BTreeMap<&str, BTreeSet<&str>> =
            included.iter().map(|s| (*s, BTreeSet::new())).collect();
        for link in retained.iter().take(edge_limit) {
            neighbors.get_mut(link.source).unwrap().insert(link.target);
            neighbors.get_mut(link.target).unwrap().insert(link.source);
        }
        let mut visited = BTreeSet::new();
        'groups: for root in &included {
            if visited.contains(root) {
                continue;
            }
            if !charge(&mut work, budget) {
                components_truncated = true;
                break;
            }
            let mut members = BTreeSet::new();
            let mut pending = vec![*root];
            visited.insert(*root);
            while let Some(current) = pending.pop() {
                members.insert(current);
                for next in &neighbors[current] {
                    if !charge(&mut work, budget) {
                        components_truncated = true;
                        break 'groups;
                    }
                    if visited.insert(*next) {
                        pending.push(*next);
                    }
                }
            }
            let ids: Vec<_> = members.into_iter().collect();
            let id = crate::util::content_hash(&serde_json::to_string(&ids).unwrap());
            components.push(json!({"id":id,"symbol_ids":ids}));
        }
    }
    report["nodes"] = symbols
        .iter()
        .filter(|s| included.contains(s.id.as_str()))
        .map(|s| node(snapshot, s))
        .collect::<Vec<_>>()
        .into();
    report["edges"] = emitted.into();
    report["components"] = components.into();
    report["seeds"] = seeds.into();
    report["nodes_in_examined_scope"] = known.len().into();
    report["edges_in_examined_scope"] = links.len().into();
    report["edges_between_returned_nodes"] = retained.len().into();
    report["work"] = work.into();
    report["work_exhausted"] =
        (!inventory_complete || !edge_scan_complete || !walk_complete || components_truncated)
            .into();
    report["nodes_truncated"] = nodes_truncated.into();
    report["edges_truncated"] = edges_truncated.into();
    report["depth_limit_reached"] = depth_limited.into();
    report["components_complete"] = (matches!(view, RepoMapView::Subsystems)
        && inventory_complete
        && edge_scan_complete
        && walk_complete
        && !nodes_truncated
        && !edges_truncated
        && !depth_limited
        && !components_truncated
        && source_complete
        && unknown == 0
        && ambiguous_excluded == 0
        && boundary == 0
        && invalid_calls == 0
        && ownerless == 0
        && !links.iter().any(|link| link.ambiguous))
    .into();
    report["components_truncated"] = components_truncated.into();
    report["unknown_calls_examined"] = unknown.into();
    report["ambiguous_calls_excluded"] = ambiguous_excluded.into();
    report["boundary_targets_excluded"] = boundary.into();
    report["invalid_source_calls_excluded"] = invalid_calls.into();
    report["ownerless_calls_excluded"] = ownerless.into();
    report
}

#[cfg(test)]
mod tests;
