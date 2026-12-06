#!/usr/bin/env python3
"""Bounded rustc THIR/source-span correspondence audit; never a full dispatch oracle."""
import argparse
import collections
import gzip
import hashlib
import json
from pathlib import Path
import re
from tree_sitter_language_pack import get_parser

ROOT = re.compile(r'^DefId\((\d+:\d+) ~ (.+)\):$')
SPAN = re.compile(r'^(.+):(\d+):(\d+): (\d+):(\d+) \(#(\d+)\)$')
FN = re.compile(r'^FnDef\(DefId\((\d+:\d+) ~ ([^)]+)\)')


def audit(source, cohort_path, dump):
    cohort = json.loads(cohort_path.read_text())
    parser = get_parser('rust')
    bodies = collections.defaultdict(list)
    sources = {}
    definitions = set()
    for path in sorted(source.rglob('*.rs')):
        rel = path.relative_to(source).as_posix()
        raw = path.read_bytes()
        sources[rel] = raw.decode().splitlines(keepends=True)
        stack = [parser.parse(raw).root_node]
        while stack:
            node = stack.pop()
            if node.type in ('function_item', 'function_signature_item'):
                name = node.child_by_field_name('name')
                if name:
                    key = (rel, *name.start_point)
                    definitions.add(key)
                    body = node.child_by_field_name('body')
                    if body:
                        bodies[(rel, *body.start_point, *body.end_point)].append(key)
            stack.extend(node.children)
    frozen = {(f['path'], *f['anchor']) for f in cohort['functions']}
    if not frozen.issubset(definitions):
        raise ValueError('Frozen CST definition anchors not retained')

    def span(text):
        match = SPAN.fullmatch(text)
        if not match or int(match[6]) != 0 or match[1] not in sources:
            return None
        path = match[1]
        sr, sc, er, ec = map(int, match.group(2, 3, 4, 5))
        lines = sources[path]
        def point(row, col):
            if row == len(lines) + 1 and col == 1:
                return row - 1, 0
            if not 1 <= row <= len(lines) or not 1 <= col <= len(lines[row - 1]) + 1:
                raise ValueError('invalid source span')
            return row - 1, len(lines[row - 1][:col - 1].encode())
        return (path, *point(sr, sc), *point(er, ec))

    owner = None
    root_body = False
    owner_bodies = {}
    calls = []
    active = []
    opener = gzip.open if dump.suffix == '.gz' else open
    with opener(dump, 'rt') as stream:
        for line in stream:
            text = line.rstrip('\n')
            match = ROOT.fullmatch(text)
            if match:
                owner = match[1]
                root_body = False
                active = []
                continue
            if text == 'body:':
                root_body = True
            if root_body and text.startswith('        span: '):
                owner_bodies[owner] = span(text.removeprefix('        span: '))
                root_body = False
            stripped = text.lstrip()
            indent = len(text) - len(stripped)
            if stripped == 'Call {':
                record = {'owner': owner, 'indent': indent}
                active.append(record)
                calls.append(record)
            if active and indent == active[-1]['indent'] + 4:
                if stripped.startswith('ty: '):
                    match = FN.match(stripped[4:])
                    if match:
                        active[-1]['target'] = match[1]
                        active[-1]['target_name'] = match[2]
                if stripped.startswith('fn_span: '):
                    active[-1]['span'] = span(stripped.removeprefix('fn_span: '))
            if active and indent == active[-1]['indent'] and stripped == '}':
                active.pop()
    mapped = {}
    for owner, body in owner_bodies.items():
        candidates = bodies.get(body, [])
        if len(candidates) == 1:
            mapped[owner] = candidates[0]
    per_owner = collections.defaultdict(list)
    for call in calls:
        if call.get('span') and call['owner'] in mapped:
            per_owner[mapped[call['owner']]].append(call)
    observed = set()
    expected = set()
    statuses = collections.Counter()
    records = []
    for function in cohort['admitted']:
        key = (function['path'], *function['anchor'])
        expected.update((key, tuple(target)) for target in function['expected'])
        for point in function['calls']:
            candidates = []
            for call in per_owner[key]:
                path, sr, sc, er, ec = call['span']
                if path == key[0] and (sr, sc) <= tuple(point) < (er, ec):
                    # Position ordering gives an exact nested-span partial order.
                    candidates.append(call)
            minimal = [c for c in candidates if not any(
                c['span'][1:3] <= d['span'][1:3] and d['span'][3:] <= c['span'][3:]
                and d['span'] != c['span'] for d in candidates)]
            targets = {c.get('target') for c in minimal}
            target = next(iter(targets)) if len(targets) == 1 else None
            if not minimal:
                status = 'no_source_call_span'
            elif len(targets) != 1:
                status = 'ambiguous_source_span'
            elif target is None:
                status = 'indirect_or_non_function_item'
            elif not target.startswith('0:'):
                status = 'external_function_item'
            elif target not in mapped:
                status = 'local_definition_without_exact_body_span'
            else:
                status = 'local_source_definition_mapped'
                observed.add((key, mapped[target]))
            statuses[status] += 1
            records.append({'caller': key, 'call_anchor': point, 'status': status,
                            'rustc_def_id': target, 'source_target': mapped.get(target)})
    def pair(value):
        return {'caller': value[0], 'target': value[1]}
    return dict(contract_version=1, status='bounded_correspondence_audit_completed',
                scope='Exact original-hygiene rustc function body spans and smallest containing call spans; static function-item identity only.',
                full_oracle=False, runtime_dispatch_proven=False, absence_proven=False,
                reference_pairs_total=len(expected), independently_confirmed_pairs=len(expected & observed),
                retained_unconfirmed_pairs=[pair(p) for p in sorted(expected - observed)],
                stage_disagreements=[pair(p) for p in sorted(observed - expected)],
                confirmed_pairs=[pair(p) for p in sorted(expected & observed)],
                rustc_bodies_total=len(owner_bodies), exact_source_bodies=len(mapped),
                call_statuses=dict(statuses), calls=records,
                thir_sha256=hashlib.sha256(dump.read_bytes()).hexdigest(),
                cohort_sha256=hashlib.sha256(cohort_path.read_bytes()).hexdigest())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('cohort', type=Path)
    parser.add_argument('thir', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    result = audit(args.source, args.cohort, args.thir)
    with args.output.open('x') as stream:
        json.dump(result, stream, indent=2)
        stream.write('\n')
    print(json.dumps({key: result[key] for key in ('reference_pairs_total', 'independently_confirmed_pairs', 'call_statuses', 'exact_source_bodies')}))


if __name__ == '__main__':
    main()
