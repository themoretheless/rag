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
from qualify_rust_corpus import evaluate
from real_rust_common_graph import normalize, score


def read(path):
    return json.loads(path.read_text())


def write(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + '\n')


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
    determinism = read(run / 'determinism/checks.json')
    assert determinism['identical_artifact_bytes'] and determinism['definition_parity_with_timed_cohort']
    final_quality = read(run / 'determinism/quality-ryu/summary.json')
    assert all(r['native_mcp_parity'] for r in final_quality['runs'])
    out.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(run / 'host.json', out / 'host.json')
    for reference in ('pins.json', 'versions.json', 'library-inputs.json'):
        shutil.copyfile(baseline / reference, out / reference)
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
    peer_quality = {k: v for k, v in read(baseline / 'comparison.json')['common_aggregate'].items() if k in {'cbm', 'gitnexus', 'ragraf'}}
    result = dict(peer_quality_reference=peer_quality, full_reference=aggregate, common_callable_pairs=common_totals, capture=latency,
        indexing=index, performance_qualified=False, all_three_compiler_applied=True,
        runtime_sha256=next(iter(binary_hashes)), prepare_sha256=hashlib.sha256(helper.read_bytes()).hexdigest(),
        scope='Pinned itoa/ryu/memchr library sources; same frozen format92 runtime and original SCIP/CST labels',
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
    readme = '''# Rust compiler check_cfg and capture scheduling — 2026-11-29

Same pinned library sources, frozen optimized format92 server, native exporter,
original 1183 labels and local Apple M4 Max / macOS27.3 environment as
[the primary peer report](../real-rust-compiler-peers-2026-11-29/README.md).
No Rust runtime rebuild, production benchmark DB access or executable replacement.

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
               'mcp_smoke_client.py', 'summarize_real_rust_comparison.py', 'report_rust_compiler_capture.py']
    frozen = out / 'harness-sources'
    frozen.mkdir()
    for source in sources:
        shutil.copyfile(Path(__file__).with_name(source), frozen / source)
    write(out / 'checks.json', dict(status='completed', performance_qualified=False, full_plan_complete=False,
        capture_runs=18, final_producer_determinism_captures=2, timed_producer_source_frozen=False,
        final_producer_byte_stable=True, rag_timing_phases=36, peer_timing_phases=54, native_mcp_parity_sites=1183,
        compiler_applied_repositories=['itoa','ryu','memchr'],
        harness_sha256={s:hashlib.sha256(Path(__file__).with_name(s).read_bytes()).hexdigest() for s in sources},
        evidence_sha256={str(f.relative_to(out)):hashlib.sha256(f.read_bytes()).hexdigest() for f in out.rglob('*') if f.is_file()}))
    print(json.dumps(dict(full_reference=aggregate, capture=latency, common=common_totals),indent=2))


if __name__ == '__main__':
    main()
