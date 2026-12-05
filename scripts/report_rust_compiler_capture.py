#!/usr/bin/env python3
"""Audit completed capture reruns and retain report/evidence without overwriting."""
import argparse
import collections
import gzip
import hashlib
import json
from pathlib import Path
import shutil
import statistics
from datetime import datetime, timezone
from qualify_rust_corpus import evaluate


def read(path):
    return json.loads(path.read_text())


def write(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + '\n')


def checked_report_context(host, formats, generated_at=None):
    """Describe observed inputs without substituting historical host/version claims."""
    if not formats or any(type(version) is not int or version <= 0 for version in formats):
        raise ValueError('actual index format evidence missing or invalid')
    if len(set(formats)) != 1:
        raise ValueError('actual index format evidence disagrees across runs')
    cpu = host.get('cpu') or host.get('cpu_model') or 'CPU unrecorded'
    operating_system = ('macOS ' + str(host['macos']) if host.get('macos') else
                        host.get('platform') or host.get('os') or 'OS unrecorded')
    return dict(index_format=formats[0], host_label=f'{cpu} / {operating_system}',
                generated_at_utc=generated_at or datetime.now(timezone.utc).isoformat())


def audit_final_controls(run, baseline):
    """Recompute final control claims from captures, native graphs and MCP rows."""
    def require(condition, message):
        if not condition:
            raise ValueError(message)

    control = run / 'determinism'
    receipt = read(control / 'checks.json')
    artifacts = sorted(control.glob('*.rust-semantics.json'))
    require(len(artifacts) == 2, 'final controls require exactly two actual artifacts')
    raw = [path.read_bytes() for path in artifacts]
    require(raw[0] == raw[1], 'final control artifact bytes differ')
    records = receipt.get('runs', [])
    require(len(records) == 2, 'final controls require two capture receipts')
    by_name = {}
    for record in records:
        command = record.get('command', [])
        require(len(command) >= 4, 'final capture receipt lacks invocation')
        name = Path(command[3]).name
        require(name not in by_name, 'duplicate final capture receipt')
        by_name[name] = record
    require(set(by_name) == {path.name for path in artifacts}, 'final capture receipt/file mismatch')
    hashes = {}
    source = (baseline / 'sources/ryu').resolve()
    fields = ('root', 'files', 'sites', 'configuration', 'cargo_options', 'provider_sha256')
    reference = read(run / 'ryu-0-w16.rust-semantics.json')
    for path, data in zip(artifacts, raw):
        digest = hashlib.sha256(data).hexdigest()
        require(by_name[path.name].get('artifact_sha256') == digest, 'final control artifact hash mismatch')
        artifact = json.loads(data)
        require(artifact.get('root') == str(source), 'final control artifact root mismatch')
        require(all(artifact.get(key) == reference.get(key) for key in fields),
                'final control definition/input parity differs from timed cohort')
        hashes[path.name] = digest
    require(receipt.get('identical_artifact_bytes') is True
            and receipt.get('definition_parity_with_timed_cohort') is True,
            'final control receipt disagrees with actual artifact verification')
    quality = control / 'quality-ryu'
    summary = read(quality / 'summary.json')
    primary = read(run / 'quality-ryu/summary.json')
    require(summary.get('source') == str(source), 'final control source mismatch')
    for key in ('binary_sha256', 'native_sha256', 'inputs'):
        require(summary.get(key) == primary.get(key), 'final control runtime/source identity mismatch: ' + key)
    inputs = summary.get('inputs', {})
    require(bool(inputs), 'final control source inputs missing')
    for relative, digest in inputs.items():
        path = (source / relative).resolve()
        require(path.is_relative_to(source) and path.is_file(), 'final control source path escaped or missing')
        require(hashlib.sha256(path.read_bytes()).hexdigest() == digest, 'final control source hash mismatch')
    oracle = read(baseline / 'ryu-oracle.json')
    modes = summary.get('runs', [])
    require(len(modes) == 2 and {item.get('mode') for item in modes} == {'ast', 'compiler'},
            'final control quality modes missing or duplicate')
    measured = {}
    formats = []
    for mode in ('ast', 'compiler'):
        actual = evaluate(read(quality / (mode + '-native.json')), oracle, source)
        actual.pop('symbols')
        saved = read(quality / (mode + '-scored.json'))
        require(json.dumps(actual, sort_keys=True) == json.dumps(saved, sort_keys=True),
                'final control native score mismatch: ' + mode)
        report = read(quality / (mode + '-report.json'))
        version = report.get('status', {}).get('versions', {}).get('index_format')
        primary_mode = next((item for item in primary.get('runs', []) if item.get('mode') == mode), {})
        require(version == primary_mode.get('status', {}).get('versions', {}).get('index_format'),
                'final control index format differs from primary runtime')
        formats.append(version)
        require(report == next(item for item in modes if item['mode'] == mode),
                'final control report/summary disagreement: ' + mode)
        require(report.get('metrics') == actual['metrics']
                and report.get('metrics_by_syntax') == actual['metrics_by_syntax'],
                'final control native metric mismatch: ' + mode)
        expected = {(case['path'], *case['range'][:2]): case['observed_candidates'] for case in actual['cases']}
        require(len(expected) == len(actual['cases']), 'duplicate final control label site')
        parity_path = quality / (mode + '-parity.json')
        require(parity_path.is_file(), 'final control MCP parity evidence missing; rerun the current qualifier')
        rows = read(parity_path)
        observed = {(row['path'], row['line'], row['column']): row['candidates'] for row in rows}
        require(len(observed) == len(rows) and observed == expected,
                'final control MCP parity mismatch: ' + mode)
        require(report.get('native_mcp_parity') is True and report.get('parity_sites') == len(expected),
                'final control MCP parity receipt disagreement: ' + mode)
        if mode == 'compiler':
            admitted = report.get('status', {}).get('capabilities', {}).get('rust_compiler', {}).get('artifacts', [])
            require(len(admitted) == 1 and admitted[0].get('status') == 'applied'
                    and admitted[0].get('accepted_sites', 0) > 0,
                    'final control compiler artifact not applied')
            require(actual['metrics']['false_positive'] == 0, 'final control false local targets')
            before = read(run / 'quality-ryu/compiler-scored.json')['cases']
            require(len(before) == len(actual['cases']), 'final control label count mismatch')
            for old, new in zip(before, actual['cases']):
                require((old['path'], old['range'], old['expected']) == (new['path'], new['range'], new['expected']),
                        'final control labels changed')
                require(new['true_positive'] >= old['true_positive'], 'final control lost correct local target')
        measured[mode] = actual['metrics']
    observed_format = checked_report_context({}, formats)['index_format']
    return dict(index_format=observed_format, identical_artifact_bytes=True, definition_parity_with_timed_cohort=True,
                artifact_sha256=hashes, metrics=measured, native_mcp_parity_sites=len(oracle['cases']))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for arg in ('run', 'baseline', 'output'):
        p.add_argument('--' + arg, type=Path, required=True)
    args = p.parse_args()
    run, baseline, out = args.run.resolve(), args.baseline.resolve(), args.output.resolve()
    captures = read(run / 'runs.json')['runs']
    rag = read(run / 'rag-timing-runs/runs.json')['runs']
    peers = read(run / 'peer-timing-runs/runs.json')['runs']
    assert (len(captures), len(rag), len(peers)) == (18, 36, 54)
    final_control_audit = audit_final_controls(run, baseline)
    from real_rust_common_graph import normalize, score
    out.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(run / 'host.json', out / 'host.json')
    for reference in ('pins.json', 'library-inputs.json'):
        shutil.copyfile(baseline / reference, out / reference)
    shutil.copyfile(baseline / 'versions.json', out / 'baseline-versions.json')
    final = out / 'final-producer-controls'
    final.mkdir()
    for path in (run / 'determinism').rglob('*'):
        if path.is_file():
            target = final / path.relative_to(run / 'determinism')
            target.parent.mkdir(parents=True, exist_ok=True)
            if path.name.endswith('.rust-semantics.json') or path.name.endswith('-native.json'):
                with gzip.open(str(target) + '.gz', 'wb') as destination:
                    destination.write(path.read_bytes())
            else:
                shutil.copyfile(path, target)
    if (run / 'diagnostics').exists():
        shutil.copytree(run / 'diagnostics', out / 'diagnostics')
    scores = {}
    common = collections.defaultdict(list)
    binary_hashes = set()
    formats = [final_control_audit['index_format']]
    helper = Path(captures[0]['command'][captures[0]['command'].index('--prepare-binary') + 1])
    for name in ('itoa', 'ryu', 'memchr'):
        source = (baseline / 'sources' / name).resolve()
        oracle = read(baseline / (name + '-oracle.json'))
        cohort = read(baseline / (name + '-common-cohort.json'))
        quality = run / ('quality-' + name)
        directory = out / ('quality-' + name)
        directory.mkdir()
        summary = read(quality / 'summary.json')
        binary_hashes.add(summary['binary_sha256'])
        assert all(hashlib.sha256((source / path).read_bytes()).hexdigest() == digest for path, digest in summary['inputs'].items())
        scores[name] = {}
        for mode in ('ast', 'compiler'):
            native = read(quality / (mode + '-native.json'))
            actual = evaluate(native, oracle, source)
            actual.pop('symbols')
            saved = read(quality / (mode + '-scored.json'))
            assert json.dumps(actual, sort_keys=True) == json.dumps(saved, sort_keys=True), (name, mode)
            report = read(quality / (mode + '-report.json'))
            formats.append(report.get('status', {}).get('versions', {}).get('index_format'))
            assert report['native_mcp_parity'] and report['metrics'] == actual['metrics']
            assert actual['metrics']['false_positive'] == 0
            if mode == 'compiler':
                prior_path = baseline / ('quality-' + name) / ('compiler-scored.json' if name != 'ryu' else 'ast-scored.json')
                prior = read(prior_path)
                assert len(prior['cases']) == len(actual['cases'])
                for before, after in zip(prior['cases'], actual['cases']):
                    assert (before['path'], before['range'], before['expected']) == (after['path'], after['range'], after['expected'])
                    assert after['true_positive'] >= before['true_positive'], (name, before['path'], before['range'])
                artifacts = report['status']['capabilities']['rust_compiler']['artifacts']
                assert len(artifacts) == 1 and artifacts[0]['status'] == 'applied', name
            scores[name][mode] = actual['metrics']
            pairs, unmapped = normalize('rag', native, cohort['functions'], source)
            measured = score(cohort['admitted'], pairs)
            measured['unmappable_rows_total'] = len(unmapped)
            common[mode].append(measured)
            write(directory / (mode + '-report.json'), report)
            write(directory / (mode + '-scored.json'), actual)
            with gzip.open(directory / (mode + '-native.json.gz'), 'wb') as target:
                target.write((quality / (mode + '-native.json')).read_bytes())
        write(directory / 'summary.json', summary)
        reference = None
        for sample in [r for r in captures if r['repo'] == name]:
            assert sample['definition_parity']
            label = f"{name}-{sample['repeat']}-w{sample['window']}"
            artifact = read(run / (label + '.rust-semantics.json'))
            identity = {k: artifact[k] for k in ('root', 'files', 'sites', 'configuration', 'cargo_options', 'provider_sha256')}
            if reference is None:
                reference = identity
            assert identity == reference
            if name == 'ryu':
                assert artifact['capture']['build_script']['cfgs'] == ['check_cfg']
                assert 'check_cfg' in artifact['capture']['settings']['cargo']['cfgs']
            if name != 'ryu':
                old = read(baseline / ('memchr-retry.rust-semantics.json' if name == 'memchr' else name + '.rust-semantics.json'))
                assert identity == {k: old[k] for k in identity}, name
            with gzip.open(out / (label + '.capture.json.gz'), 'wb') as target:
                target.write((run / (label + '.rust-semantics.json')).read_bytes())
            for suffix in ('.stdout', '.stderr', '.rust-semantics.stderr.log'):
                shutil.copyfile(run / (label + suffix), out / (label + suffix))
    assert len(binary_hashes) == 1
    aggregate = {mode: {k: sum(v[mode][k] for v in scores.values())
        for k in ('labelled_sites', 'local_positive_sites', 'external_negative_sites', 'true_positive', 'false_positive', 'false_negative')}
        for mode in ('ast', 'compiler')}
    assert aggregate['compiler']['labelled_sites'] == 1183
    assert aggregate['compiler']['local_positive_sites'] == 570
    common_totals = {mode: {k: sum(v[k] for v in values) for k in
        ('callers', 'labelled_calls', 'true_positive', 'false_positive', 'false_negative', 'unmappable_rows_total')}
        for mode, values in common.items()}
    latency = collections.defaultdict(dict)
    for name in ('itoa', 'ryu', 'memchr'):
        for window in (1, 16):
            values = [r['elapsed'] for r in captures if r['repo'] == name and r['window'] == window]
            assert len(values) == 3
            latency[name][str(window)] = dict(samples=values, median=statistics.median(values), minimum=min(values), maximum=max(values))
    index = collections.defaultdict(lambda: collections.defaultdict(dict))
    for name in ('itoa', 'ryu', 'memchr'):
        for tool in ('rag-ast', 'rag-compiler', 'cbm', 'gitnexus', 'ragraf'):
            for phase in ('fresh_index', 'unchanged'):
                values = [r['wall_seconds'] for r in rag + peers if r['repo'] == name and r['tool'] == tool and r['phase'] == phase]
                assert len(values) == 3, (name, tool, phase)
                index[name][tool][phase] = dict(samples=values, median=statistics.median(values))
    context = checked_report_context(read(run / 'host.json'), formats)
    peer_quality = {k: v for k, v in read(baseline / 'comparison.json')['common_aggregate'].items() if k in {'cbm', 'gitnexus', 'ragraf'}}
    result = dict(report_context=context, final_control_audit=final_control_audit, peer_quality_reference=peer_quality, full_reference=aggregate, common_callable_pairs=common_totals, capture=latency,
        indexing=index, performance_qualified=False, all_three_compiler_applied=True,
        runtime_sha256=next(iter(binary_hashes)), prepare_sha256=hashlib.sha256(helper.read_bytes()).hexdigest(),
        scope=f"Pinned itoa/ryu/memchr library sources; observed index format{context['index_format']} runtime and original SCIP/CST labels",
        limitation='SCIP/LSP share rust-analyzer lineage. Busy desktop; different tool work; capture costs excluded from index timer.')
    write(out / 'result.json', result)
    write(out / 'capture-runs.json', dict(runs=captures))
    write(out / 'common-score-cases.json', dict(common))
    write(out / 'per-repository-scores.json', scores)
    for folder in ('rag-timing-runs', 'peer-timing-runs'):
        destination = out / folder
        destination.mkdir()
        for path in (run / folder).rglob('*'):
            if path.is_file() and (path.name == 'runs.json' or path.suffix in {'.stdout', '.stderr'}):
                target = destination / path.relative_to(run / folder)
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, target)
    rows = []
    for name in ('itoa', 'ryu', 'memchr'):
        before, after = (latency[name][str(w)]['median'] for w in (1, 16))
        rows.append(f'| {name} | {before:.3f} | {after:.3f} | {(1-after/before)*100:.1f}% |')
    readme = f'''# Rust compiler check_cfg and capture scheduling

Report generated at {context['generated_at_utc']} (UTC).
Observed runtime index format: {context['index_format']}.
Recorded host: {context['host_label']} (host.json).
Pinned library sources and original 1183 labels follow
[the primary peer report](../real-rust-compiler-peers-2026-11-29/README.md).
Runtime binary identities are checked across the quality/control runs. The copied
baseline-versions.json describes the earlier baseline, not current runtime
package provenance. Report generation does not rebuild the runtime, open a
production benchmark database or replace installed executables.

## Capture

Each cell is a median of three fresh rust-analyzer processes and disposable
mirrors. Baseline: window1/LRU128. Candidate: window16/LRU512. Alternating order;
OS caches not flushed; no overlap between these runners' timed workloads.
External busy-machine activity is retained in capture-runs.json. All six captures
per repository have exactly equal input/configuration/provider/definition answers.
For itoa/memchr these also exactly equal the preceding frozen snapshots.

| Repository | Baseline, s | Candidate, s | Observed reduction |
|---|---:|---:|---:|
''' + '\n'.join(rows) + '''

The candidate is opt-in: `--request-window 16 --syntax-cache 512`. Defaults
remain window1/LRU128 because memchr regressed in these controls. This is a
measured configuration option, not a qualified universal speedup.

The timed cohort precedes normalization of random temporary package-id provenance.
Final producer controls (separate, not pooled into timings) capture Ryu twice with
exactly identical artifact bytes and the same definition answers as the cohort,
and pass another237-site native/MCP gate. Final harness copies are retained;
producer source bytes were not frozen across the earlier timed cohort.

Ryu now successfully captures real build-script `check_cfg`, verified with offline
Cargo library checks and passed to LSP. Previously it was rejected, not a fast
successful capture. Build verification is included in total capture. Unsupported
environment/link/generated-file effects remain rejected. Missing benchmark targets
in library fixtures receive recorded, uncompiled placeholders only in the mirror.

## Graph and index

''' + f"Full local-positive correspondence: AST {aggregate['ast']['true_positive']}/570 -> compiler {aggregate['compiler']['true_positive']}/570; zero false local targets. All1183 native/MCP sites match. Compiler artifacts apply for all three repositories. Common100 callable pairs: AST {common_totals['ast']['true_positive']}, compiler {common_totals['compiler']['true_positive']}; see per-case evidence.\n\n" + '''SCIP and compiler use the same rust-analyzer family; this is bounded frozen
reference correspondence, not independent universal Rust accuracy. Inactive
branches remain in the original denominator. Peer quality and exact coverage/pins
are retained from the preceding identical-input report; peer CLI times are rerun.

Fresh/unchanged index medians (seconds, three repeats):

| Tool | itoa | ryu | memchr |
|---|---:|---:|---:|
'''
    for tool in ('rag-ast', 'rag-compiler', 'cbm', 'gitnexus', 'ragraf'):
        cells = [' / '.join(f"{index[name][tool][phase]['median']:.3f}" for phase in ('fresh_index', 'unchanged')) for name in ('itoa','ryu','memchr')]
        readme += '| ' + tool + ' | ' + ' | '.join(cells) + ' |\n'
    readme += '\nCommon peer quality reference (unchanged code/input pins):\n\n| Tool | Confirmed /100 | Extra mapped pairs |\n|---|---:|---:|\n'
    for tool, value in peer_quality.items():
        readme += f"| {tool} | {value['true_positive']} | {value['false_positive']} |\n"
    readme += '''
Compiler capture costs above are additional to ready-snapshot indexing. Tool work
is different (mock16 embeddings versus skip-FTS graph versus lexical/no-CPG).
CLI/MCP restart overhead included. OS caches not flushed. External compiler/test
processes were active; performance_qualified=false. No general speed/RSS winner.
Original ten requirements and supplemental plan remain open.

Reproduce with scripts/bench_rust_compiler_capture.py, then
qualify_real_rust_compiler.py, bench_real_rust_rag.py and
bench_real_rust_peers.py with new output directories; finally run
report_rust_compiler_capture.py. The retained final-producer-controls/driver.py
records the two final control captures and native/MCP invocation; rebase its
output root to a new owned directory before re-running. Compiler artifacts need
recapture when source roots move. All result JSON, per-case graphs and raw logs are
retained here; frozen sources/runtime backup receipt is in the primary report.
'''
    (out / 'README.md').write_text(readme)
    (out / 'PROTOCOL.md').write_text('Three alternating repeats per repository/configuration; fresh process and source mirror each time; OS caches not flushed. Baseline window1/LRU128 versus candidate window16/LRU512. All source/config/provider/definition answers checked for exact parity before accepting each sample. Native/MCP frozen-label quality runs follow the capture cohort, then RAG indexing and peer CLI timings run serially. Current root-package build cfg is verified in an offline Cargo --lib check; no proc-macro/generated-file/env/link semantics accepted. All timing samples and external-process observations retained; busy-host dispersion prevents performance qualification. Peer quality is reused from the prior pinned identical-input report; peer times are repeated here. Original full plan remains open.\n')
    sources = ['capture_rust_compiler.py', 'test_rust_compiler_capture.py', 'bench_rust_compiler_capture.py',
               'bench_real_rust_rag.py', 'bench_real_rust_peers.py', 'qualify_real_rust_compiler.py',
               'mcp_smoke_client.py', 'summarize_real_rust_comparison.py', 'report_rust_compiler_capture.py',
               'test_bench_rust_compiler_capture.py', 'test_report_rust_compiler_capture.py',
               'qualify_rust_compiler_determinism.py']
    frozen = out / 'harness-sources'
    frozen.mkdir()
    for source in sources:
        shutil.copyfile(Path(__file__).with_name(source), frozen / source)
    write(out / 'checks.json', dict(report_context=context, status='completed', performance_qualified=False, full_plan_complete=False,
        capture_runs=18, final_producer_determinism_captures=2, timed_producer_source_frozen=False,
        final_producer_byte_stable=final_control_audit['identical_artifact_bytes'], rag_timing_phases=36, peer_timing_phases=54, native_mcp_parity_sites=1183,
        compiler_applied_repositories=['itoa','ryu','memchr'],
        harness_sha256={s:hashlib.sha256(Path(__file__).with_name(s).read_bytes()).hexdigest() for s in sources},
        evidence_sha256={str(f.relative_to(out)):hashlib.sha256(f.read_bytes()).hexdigest() for f in out.rglob('*') if f.is_file()}))
    print(json.dumps(dict(full_reference=aggregate, capture=latency, common=common_totals),indent=2))


if __name__ == '__main__':
    main()
