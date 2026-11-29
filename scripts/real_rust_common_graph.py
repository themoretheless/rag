#!/usr/bin/env python3
"""Conservative, closed-caller comparison for products without occurrence columns.

Frozen SCIP cases are a reference, not independent proof of rust-analyzer itself.
Only callers whose every parsed call has a label, and which contain no macro,
are admitted. Missing/ambiguous product anchors remain explicitly unmappable.
"""
import collections
import json
from pathlib import Path
import re
from tree_sitter_language_pack import get_parser


def inventory(source):
    functions = []
    parser = get_parser('rust')
    for path in sorted(source.rglob('*.rs')):
        if any(p in {'.git', '.gitnexus', '.ragraf', 'target'} for p in path.parts):
            continue
        data = path.read_bytes()
        tree = parser.parse(data)
        def anchor(node):
            if node.type in ('identifier', 'field_identifier', 'type_identifier'):
                return node
            for field in ('name', 'field', 'function'):
                child = node.child_by_field_name(field)
                if child is not None:
                    return anchor(child)
            return None
        def visit(node, owner=None):
            if node.type in ('function_item', 'function_signature_item'):
                name = node.child_by_field_name('name')
                if name is None:
                    return
                owner = dict(path=path.relative_to(source).as_posix(), name=data[name.start_byte:name.end_byte].decode(),
                             anchor=[name.start_point.row, name.start_point.column],
                             start=node.start_point.row, end=node.end_point.row,
                             calls=[], macros=False, unsupported=False)
                functions.append(owner)
            if owner is not None:
                if node.type == 'closure_expression':
                    owner['unsupported'] = True
                if node.type == 'macro_invocation':
                    owner['macros'] = True
                if node.type == 'call_expression':
                    name = anchor(node.child_by_field_name('function'))
                    if name is None:
                        owner['unsupported'] = True
                    else:
                        owner['calls'].append([name.start_point.row, name.start_point.column])
            for child in node.named_children:
                visit(child, owner)
        visit(tree.root_node)
    return functions


def key(f):
    return (f['path'], *f['anchor'])


def closed_callers(functions, oracle):
    labels = {(c['path'], *c['range'][:2]): c for c in oracle['cases'] if c['syntax_class'] == 'direct_call'}
    admitted = []
    excluded = collections.Counter()
    for f in functions:
        if not f['calls']:
            continue
        reason = 'macro_body' if f['macros'] else 'unsupported_call_anchor' if f['unsupported'] else None
        cases = [labels.get((f['path'], *p)) for p in f['calls']]
        if any(c is None for c in cases):
            reason = reason or 'unlabelled_call'
        if reason:
            excluded[reason] += 1
            continue
        expected = {tuple([t['path'], *t['range'][:2]]) for c in cases for t in c['expected']}
        if not expected.issubset({key(target) for target in functions}):
            excluded['non_callable_label_target'] += 1
            continue
        admitted.append(dict(**f, expected=sorted(expected), labelled_calls=len(cases)))
    return admitted, dict(excluded)


def locate(functions, path, line, name):
    if not path or line is None or line == '':
        return None
    path = path.replace('\\', '/')
    name = str(name).split('::')[-1].split('.')[-1]
    found = [f for f in functions if f['path'] == path and f['name'] == name and f['start'] <= line <= f['anchor'][0]]
    return key(found[0]) if len(found) == 1 else None


def normalize(tool, graph, functions, source):
    pairs = collections.defaultdict(set)
    unmappable = []
    def relative(path):
        if path and Path(path).is_absolute():
            try: return Path(path).relative_to(source).as_posix()
            except ValueError: return None
        return path
    def put(a, b, row):
        if a is None or b is None:
            unmappable.append(row)
        if a is not None and b is not None:
            pairs[a].add(b)
    if tool == 'rag':
        by_id = {s['id']: s for s in graph['symbols']}
        for edge in graph['bound_references']:
            r = edge['reference']
            if not r['is_call'] or not r['caller']:
                continue
            caller = by_id.get(r['caller'])
            a = locate(functions, relative(caller['path']), caller['start_line'] - 1, caller['name']) if caller else None
            for target in edge['candidates']:
                s = by_id.get(target)
                b = locate(functions, relative(s['path']), s['start_line'] - 1, s['name']) if s else None
                put(a, b, dict(reference=r, target=s))
    elif tool == 'cbm':
        for row in graph['rows']:
            ap, al, an, bp, bl, bn, props = row
            put(locate(functions, relative(ap), int(al)-1, an), locate(functions, relative(bp), int(bl)-1, bn), row)
    elif tool == 'gitnexus':
        for row in graph['rows']:
            ap, al, an, bp, bl, bn = row
            put(locate(functions, relative(ap), int(al) if al else None, an), locate(functions, relative(bp), int(bl) if bl else None, bn), row)
    elif tool == 'ragraf':
        by_id = {s['node_id']: s for s in graph['nodes']}
        for edge in graph['edges']:
            if edge['kind'] not in ('calls', 'calls_heuristic'):
                continue
            a, b = by_id.get(edge['src']), by_id.get(edge['dst'])
            # External heuristic names aren't local graph targets.
            if b is not None and b['kind'] == 'external':
                continue
            put(locate(functions, relative(a['path']), int(a['start_line'])-1, a['name']) if a else None,
                locate(functions, relative(b['path']), int(b['start_line'])-1, b['name']) if b else None, edge)
    else:
        raise ValueError(tool)
    return pairs, unmappable


def score(admitted, pairs):
    cases=[]
    for f in admitted:
        expected = {tuple(v) for v in f['expected']}
        actual = pairs.get(key(f), set())
        cases.append(dict(caller=key(f), expected=sorted(expected), actual=sorted(actual, key=str),
                          true_positive=len(expected & actual), false_positive=len(actual-expected),
                          false_negative=len(expected-actual), exact=expected==actual, labelled_calls=f['labelled_calls']))
    tp=sum(c['true_positive'] for c in cases);fp=sum(c['false_positive'] for c in cases);fn=sum(c['false_negative'] for c in cases)
    return dict(callers=len(cases), labelled_calls=sum(c['labelled_calls'] for c in cases),
                true_positive=tp,false_positive=fp,false_negative=fn,
                precision=tp/(tp+fp) if tp+fp else None,recall=tp/(tp+fn) if tp+fn else None,
                exact_callers=sum(c['exact'] for c in cases),cases=cases)
