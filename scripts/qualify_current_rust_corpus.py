#!/usr/bin/env python3
"""Fresh provider capture and current native/MCP retention on the pinned Rust corpus.

Functional qualification only. No indexing-speed, runtime-dispatch or independent
oracle claim. All executable/harness inputs are frozen or checked by hash.
"""
import argparse
import collections
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
from mcp_smoke_client import McpClient
from real_rust_common_graph import normalize, score


def digest(path):
    value = hashlib.sha256()
    with path.open('rb') as source:
        for block in iter(lambda: source.read(1024 * 1024), b''):
            value.update(block)
    return value.hexdigest()


def read(path):
    if path.suffix == '.gz':
        with gzip.open(path, 'rt') as source:
            return json.load(source)
    return json.loads(path.read_text())


def save(path, data):
    with path.open('x') as destination:
        json.dump(data, destination, indent=2)
        destination.write('\n')


def freeze(source, destination):
    before = digest(source)
    shutil.copy2(source, destination)
    if before != digest(source) or before != digest(destination):
        raise ValueError('changed freeze input: ' + str(source))
    return dict(source=str(source.resolve()), path=str(destination.resolve()), sha256=before)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ('sources', 'baseline', 'ryu_baseline', 'binary', 'native', 'prepare', 'rust_analyzer', 'output', 'report'):
        parser.add_argument('--' + arg.replace('_', '-'), type=Path, required=True)
    parser.add_argument('--toolchain', required=True)
    parser.add_argument('--expected-rustc-sha256', required=True)
    parser.add_argument('--expected-index-format', type=int, default=95)
    args = parser.parse_args()
    sources = args.sources.resolve()
    baseline = args.baseline.resolve()
    manifest = read(baseline / 'library-inputs.json')
    expected = {str(Path(repo) / name): sha for repo, files in manifest.items() for name, sha in files.items()}
    def verify_sources():
        actual = {str(path.relative_to(sources)): digest(path) for path in sources.rglob('*') if path.is_file()}
        if actual != expected or any(path.is_symlink() for path in sources.rglob('*')):
            raise ValueError('pinned library input inventory/hash changed')
    verify_sources()
    rustc = Path(subprocess.check_output(['rustup', 'which', '--toolchain', args.toolchain, 'rustc'], text=True).strip())
    if digest(rustc) != args.expected_rustc_sha256:
        raise ValueError('compiler identity differs from pinned configuration')
    provider_hash = digest(args.rust_analyzer.resolve())
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    harness = output / 'harness'; harness.mkdir()
    inputs = {}
    for name in ('capture_rust_compiler.py', 'qualify_real_rust_compiler.py', 'qualify_rust_corpus.py',
                 'scip_binding_labels.py', 'mcp_smoke_client.py', 'real_rust_common_graph.py', Path(__file__).name):
        inputs[name] = freeze(Path(__file__).with_name(name), harness / name)
    binaries = output / 'bin'; binaries.mkdir()
    for name in ('binary', 'native', 'prepare'):
        inputs[name] = freeze(getattr(args, name).resolve(), binaries / name)
    save(output / 'frozen-inputs.json', inputs)
    commands = []
    def execute(label, command, timeout=1800):
        started = time.monotonic()
        with (output / (label + '.stdout')).open('x') as stdout, (output / (label + '.stderr')).open('x') as stderr:
            result = subprocess.run(command, stdout=stdout, stderr=stderr, timeout=timeout)
        command_record = dict(label=label, command=command, exit_code=result.returncode,
            wall_seconds=time.monotonic() - started, performance_measurement=False)
        commands.append(command_record)
        save(output / (label + '.command.json'), command_record)
        if result.returncode:
            raise RuntimeError(label + ' failed; inspect its captured stderr')
    # Prove current producer/native pair compatibility before costly provider work.
    probe_source = output / 'probe-source'; probe_source.mkdir()
    (probe_source / 'lib.rs').write_text('pub fn ping() {}\n')
    with tempfile.TemporaryDirectory(prefix='rag-code-quality-') as directory:
        root = Path(directory)
        (root / '.qualification-owned').write_text('rag code quality temporary store\n')
        with McpClient(binaries / 'binary', root, probe_source) as client:
            client.call('ingest_file', dict(path=str(probe_source / 'lib.rs'), wing='probe'))
            client.call('index_code', {})
            status = client.call('index_status', dict(project='probe'))
            if status['versions']['index_format'] != args.expected_index_format:
                raise ValueError('server is not the required current extraction format')
        execute('pair-probe', [str(binaries / 'native'), str(root), str(output / 'pair-probe.json')])
        if not any(s['name'] == 'ping' for s in read(output / 'pair-probe.json')['symbols']):
            raise ValueError('native probe missing its source definition')
    captures = output / 'captures'; captures.mkdir()
    summary = {}
    aggregate = collections.defaultdict(lambda: collections.Counter())
    common = collections.defaultdict(lambda: collections.Counter())
    for repo in ('itoa', 'ryu', 'memchr'):
        verify_sources()
        artifact = captures / (repo + '.rust-semantics.json')
        command = [sys.executable, str(harness / 'capture_rust_compiler.py'), str(sources / repo), str(artifact),
            '--prepare-binary', str(binaries / 'prepare'), '--rust-analyzer', str(args.rust_analyzer.resolve()),
            '--toolchain', args.toolchain, '--timeout', '600', '--prepare-timeout', '600']
        if repo == 'ryu':
            command.append('--allow-build-scripts')
        execute('capture-' + repo, command)
        current = read(artifact)
        previous_path = args.ryu_baseline if repo == 'ryu' else baseline / 'captures' / (repo + '-compiler-capture.json')
        previous = read(previous_path)
        if any(current[key] != previous[key] for key in ('root', 'files', 'cargo_options', 'configuration')):
            raise ValueError('capture inputs/configuration differ from pinned baseline: ' + repo)
        def sites(value):
            return {(v['path'], v['line'], v['column']): v for v in value['sites']}
        old_sites, new_sites = sites(previous), sites(current)
        if old_sites.keys() != new_sites.keys():
            raise ValueError('capture site inventory changed: ' + repo)
        answers_changed = sum(old_sites[key] != new_sites[key] for key in old_sites)
        quality = output / ('quality-' + repo)
        execute('quality-' + repo, [sys.executable, str(harness / 'qualify_real_rust_compiler.py'),
            '--binary', str(binaries / 'binary'), '--native', str(binaries / 'native'), '--prepare', str(binaries / 'prepare'),
            '--source', str(sources / repo), '--oracle', str(baseline / 'labels' / (repo + '.json')),
            '--output', str(quality), '--artifact', str(artifact)])
        cohort = read(baseline / 'common-cohort' / (repo + '.json'))
        per_mode = {}
        for mode in ('ast', 'compiler'):
            report = read(quality / (mode + '-report.json'))
            if report['status']['versions']['index_format'] != args.expected_index_format or not report['native_mcp_parity']:
                raise ValueError('format/parity failure: ' + repo + '/' + mode)
            scored = read(quality / (mode + '-scored.json'))
            prior = read(baseline / 'quality' / repo / (('ast' if repo == 'ryu' else mode) + '-scored.json'))
            lost = 0
            if len(prior['cases']) != len(scored['cases']):
                raise ValueError('label denominator changed')
            for before, after in zip(prior['cases'], scored['cases']):
                if (before['path'], before['range'], before['expected']) != (after['path'], after['range'], after['expected']):
                    raise ValueError('frozen reference changed')
                lost += max(0, before['true_positive'] - after['true_positive'])
            if lost or scored['metrics']['false_positive']:
                raise ValueError('quality regression: ' + repo + '/' + mode)
            aggregate[mode].update({key: scored['metrics'][key] for key in ('labelled_sites', 'local_positive_sites',
                'external_negative_sites', 'true_positive', 'false_positive', 'false_negative')})
            pairs, unmapped = normalize('rag', read(quality / (mode + '-native.json')), cohort['functions'], sources / repo)
            paired = score(cohort['admitted'], pairs)
            paired['unmappable_rows_total'] = len(unmapped)
            common[mode].update({key: paired[key] for key in ('callers','labelled_calls','true_positive','false_positive','false_negative','unmappable_rows_total')})
            per_mode[mode] = dict(metrics=scored['metrics'], common=paired, lost=lost,
                parity_sites=report['parity_sites'], index_format=args.expected_index_format)
        summary[repo] = dict(provider_sha256=current['provider_sha256'], previous_provider_sha256=previous['provider_sha256'],
            capture_sites=len(new_sites), changed_definition_answers=answers_changed, runs=per_mode)
        print(repo, 'CURRENT_CAPTURE_NATIVE_MCP_PASSED', flush=True)
    verify_sources()
    if digest(rustc) != args.expected_rustc_sha256 or digest(args.rust_analyzer.resolve()) != provider_hash:
        raise ValueError('compiler/provider changed during qualification')
    if aggregate['compiler']['labelled_sites'] != 1183 or aggregate['compiler']['local_positive_sites'] != 570:
        raise ValueError('original corpus denominator changed')
    result = dict(status='passed', repositories=summary, aggregate=dict(aggregate), common=dict(common),
        index_format=args.expected_index_format, rustc_sha256=args.expected_rustc_sha256,
        rustc_version=subprocess.check_output([str(rustc), '--version', '--verbose'], text=True),
        provider_sha256=provider_hash, frozen_inputs=inputs, commands=commands,
        source_inventory_sha256=digest(baseline / 'library-inputs.json'),
        native_mcp_parity_sites=1183, production_database_opened=False, performance_qualified=False,
        oracle_independent_of_provider=False,
        scope='Fresh current producer observations; fixed library/cfg/SCIP source reference; current-engine functional retention only')
    save(output / 'summary.json', result)
    report = args.report.resolve(); report.mkdir(parents=True, exist_ok=True)
    save(report / 'current-corpus.json', result)
    for repo in summary:
        destination = report / ('quality-' + repo); destination.mkdir()
        for path in (output / ('quality-' + repo)).iterdir():
            if path.is_file():
                if path.name.endswith('-native.json'):
                    with gzip.open(destination / (path.name + '.gz'), 'wb') as target:
                        target.write(path.read_bytes())
                else:
                    shutil.copyfile(path, destination / path.name)
        with gzip.open(report / (repo + '-compiler-capture.json.gz'), 'wb') as target:
            target.write((captures / (repo + '.rust-semantics.json')).read_bytes())
    shutil.copytree(harness, report / 'harness')
    for path in output.iterdir():
        if path.is_file() and path.suffix in ('.json','.stdout','.stderr'):
            shutil.copyfile(path, report / path.name)
    print(json.dumps(dict(aggregate=dict(aggregate),common=dict(common)), indent=2))


if __name__ == '__main__':
    main()
