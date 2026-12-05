#!/usr/bin/env python3
"""Actual paired normal/tests compiler capture and test-query admission lifecycle."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from mcp_smoke_client import McpClient


class Client(McpClient):
    def request(self, method, params, timeout=600, expect_error=False):
        return super().request(method, params, timeout=timeout, expect_error=expect_error)


def has_compiler(value):
    if isinstance(value, dict):
        return value.get('provenance') == 'compiler_snapshot' or any(has_compiler(v) for v in value.values())
    return isinstance(value, list) and any(has_compiler(v) for v in value)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('binary', 'prepare', 'rust-analyzer', 'output'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--toolchain', default='stable')
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    fixture = Path(__file__).resolve().parents[1] / 'tests/fixtures/code-intelligence/rust-compiler-test-view'
    environment = {k: v for k, v in os.environ.items() if k not in
                   ('RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'CARGO_BUILD_TARGET', 'CARGO_TARGET_DIR')}
    environment.update(RUSTUP_TOOLCHAIN=args.toolchain, CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='1')
    with tempfile.TemporaryDirectory(prefix='rag-compiler-test-view-') as temporary:
        root = Path(temporary).resolve()
        source = root / 'source'
        shutil.copytree(fixture, source)
        cfg = subprocess.check_output(['rustup', 'run', args.toolchain, 'rustc', '--print', 'cfg'], env=environment, text=True).splitlines()
        host = next(line.split(': ', 1)[1] for line in subprocess.check_output(
            ['rustup', 'run', args.toolchain, 'rustc', '--version', '--verbose'], env=environment, text=True).splitlines() if line.startswith('host: '))
        flags, values = [], {}
        for item in cfg:
            key, separator, value = item.partition('=')
            if separator:
                values.setdefault(key, []).append(json.loads(value))
            else:
                flags.append(item)
        manifest = source / 'Cargo.toml'
        with manifest.open('a') as stream:
            stream.write('\n[package.metadata.rag.graph]\nversion=1\ntarget_kind="lib"\ndefault_features=true\nfeatures=[]\n')
            stream.write('target_triple=' + json.dumps(host) + '\ncfg_flags=' + json.dumps(flags) + '\n[package.metadata.rag.graph.cfg_values]\n')
            stream.write(''.join(key + '=' + json.dumps(value) + '\n' for key, value in values.items()))
        artifacts = {}
        for view in ('normal', 'tests'):
            artifact = root / (view + '.rust-semantics.json')
            command = [sys.executable, str(Path(__file__).with_name('capture_rust_compiler.py')), str(source), str(artifact),
                       '--prepare-binary', str(args.prepare.resolve()), '--rust-analyzer', str(args.rust_analyzer.resolve()),
                       '--toolchain', args.toolchain, '--view', view, '--timeout', '600', '--prepare-timeout', '240']
            with (output / (view + '.stdout')).open('x') as stdout, (output / (view + '.stderr')).open('x') as stderr:
                subprocess.run(command, stdout=stdout, stderr=stderr, check=True)
            captured = json.loads(artifact.read_text())
            assert captured.get('view', 'normal') == view
            artifacts[view] = (artifact, captured)
            (output / (view + '-capture.json')).write_text(json.dumps(captured, indent=2) + '\n')
        assert artifacts['normal'][1]['files'] == artifacts['tests'][1]['files']
        settings = artifacts['tests'][1]['capture']['settings']
        assert settings['cargo']['cfgs'] == []
        assert len(settings['linkedProjects']) == 1 and len(settings['linkedProjects'][0]['crates']) == 1
        assert 'test' in settings['linkedProjects'][0]['crates'][0]['cfg']
        assert artifacts['tests'][1]['capture']['build_script']['root_only_cfg']
        assert artifacts['tests'][1]['capture']['build_script']['tests_executed'] is False
        store = root / 'store'
        store.mkdir()
        rust = source / 'src/lib.rs'
        original = rust.read_text()
        with Client(args.binary, store, root) as client:
            for name in artifacts['normal'][1]['files']:
                client.call('ingest_file', dict(path=str(source / name), wing='fixture'))
            client.call('index_code', {})
            query = dict(project='fixture', symbols=['User::save'], limit=100)
            before = client.call('affected_tests', query)
            assert before['items'] == [], before
            client.call('ingest_file', dict(path=str(artifacts['normal'][0]), wing='fixture'))
            normal_index = client.call('index_code', {})
            still_static = client.call('affected_tests', query)
            assert still_static['items'] == [], still_static
            client.call('ingest_file', dict(path=str(artifacts['tests'][0]), wing='fixture'))
            paired_index = client.call('index_code', {})
            after = client.call('affected_tests', query)
            assert after['rust_compiler']['view'] == 'tests' and len(after['rust_compiler']['artifacts']) == 1, after
            assert after['rust_compiler']['artifacts'][0]['status'] == 'applied', after
            assert after['rust_compiler']['artifacts'][0]['accepted_sites'] > 0, after
            assert [item['symbol']['name'] for item in after['items']] == ['tests_api'], after
            assert has_compiler(after['items']), after
            assert after['safe_to_skip_unlisted_tests'] is False
            normal_status = client.call('index_status', dict(project='fixture'))['capabilities']['rust_compiler']
            assert len(normal_status['artifacts']) == 1 and normal_status['artifacts'][0]['status'] == 'applied', normal_status
            assert normal_status['artifacts'][0]['view'] == 'normal'
            normal_calls = client.call('callees', dict(project='fixture', path=str(rust), symbol='normal_route', limit=100))
            assert has_compiler(normal_calls), normal_calls
            warm = client.call('index_code', {})
            assert not warm['revision_created'] and warm['index_revision'] == paired_index['index_revision'], warm
            try:
                changed = original.replace('\n        7\n', '\n        8\n', 1)
                assert changed != original
                rust.write_text(changed)
                client.call('ingest_file', dict(path=str(rust), wing='fixture'))
                stale = client.call('affected_tests', query)
                assert not has_compiler(stale['items']) and stale['stale_documents_total'] > 0, stale
                client.call('index_code', {})
                rejected = client.call('affected_tests', query)
                assert rejected['rust_compiler']['artifacts'][0]['status'] == 'rejected', rejected
                assert not has_compiler(rejected['items']), rejected
            finally:
                rust.write_text(original)
                client.call('ingest_file', dict(path=str(rust), wing='fixture'))
                client.call('index_code', {})
            restored = client.call('affected_tests', query)
            assert restored['rust_compiler']['artifacts'][0]['status'] == 'applied' and has_compiler(restored['items']), restored
        # Independent executable assertions run only on another owned copy.
        compiled_source = root / 'independent-source'
        shutil.copytree(source, compiled_source)
        tested = subprocess.run(['cargo', 'test', '--offline', '--lib', '--manifest-path', str(compiled_source / 'Cargo.toml')],
                                env=dict(environment, CARGO_TARGET_DIR=str(root / 'independent-target')), capture_output=True, text=True, timeout=240)
        (output / 'independent.stdout').write_text(tested.stdout)
        (output / 'independent.stderr').write_text(tested.stderr)
        assert tested.returncode == 0 and '1 passed' in tested.stdout, tested.stderr
        result = dict(status='passed', production_database_touched=False, source=str(source),
                      binary_sha256=hashlib.sha256(args.binary.read_bytes()).hexdigest(),
                      prepare_sha256=hashlib.sha256(args.prepare.read_bytes()).hexdigest(),
                      source_inputs={name: hashlib.sha256((source / name).read_bytes()).hexdigest() for name in artifacts['normal'][1]['files']},
                      normal_index=normal_index, paired_index=paired_index, before=before, still_static=still_static,
                      after=after, normal_status=normal_status, normal_calls=normal_calls, warm=warm,
                      stale=stale, rejected=rejected, restored=restored,
                      checks=['root_only_test_cfg', 'normal_test_coexistence', 'actual_test_query_compiler_admission',
                              'exact_User_save_target', 'normal_query_retained', 'warm_noop', 'stale_exclusion',
                              'changed_source_rejection', 'restoration', 'independent_unit_execution'])
        (output / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
        shutil.copytree(source, output / 'fixture')
        print(json.dumps(dict(status='passed', checks=result['checks'])), flush=True)


if __name__ == '__main__':
    main()
