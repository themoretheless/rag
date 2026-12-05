#!/usr/bin/env python3
"""Capture final Ryu controls twice and retain actual native/MCP parity evidence."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys


IDENTITY_FIELDS = ('root', 'files', 'sites', 'configuration', 'cargo_options', 'provider_sha256')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('source', 'output', 'reference', 'prepare', 'rust-analyzer', 'binary', 'native', 'oracle'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--toolchain', default='stable')
    parser.add_argument('--allow-build-scripts', action='store_true')
    parser.add_argument('--request-window', type=int, choices=range(1, 65), default=1)
    parser.add_argument('--syntax-cache', type=int, choices=(128, 256, 512, 1024), default=128)
    args = parser.parse_args()
    source = args.source.resolve()
    reference = json.loads(args.reference.read_text())
    if reference['root'] != str(source):
        raise ValueError('reference snapshot belongs to another source root')
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    capture = Path(__file__).with_name('capture_rust_compiler.py')
    artifacts, runs = [], []
    for index in range(2):
        artifact = output / f'ryu-{index}.rust-semantics.json'
        command = [sys.executable, str(capture), str(source), str(artifact),
                   '--prepare-binary', str(args.prepare.resolve()), '--rust-analyzer', str(args.rust_analyzer.resolve()),
                   '--toolchain', args.toolchain, '--request-window', str(args.request_window),
                   '--syntax-cache', str(args.syntax_cache), '--timeout', '600', '--prepare-timeout', '240']
        if args.allow_build_scripts:
            command.append('--allow-build-scripts')
        with (output / f'{index}.stdout').open('x') as stdout, (output / f'{index}.stderr').open('x') as stderr:
            subprocess.run(command, stdout=stdout, stderr=stderr, check=True)
        value = json.loads(artifact.read_text())
        if any(value[key] != reference[key] for key in IDENTITY_FIELDS):
            raise ValueError('final capture source/configuration/definition answers changed')
        artifacts.append(artifact)
        runs.append(dict(command=command, stages=json.loads((output / f'{index}.stdout').read_text()),
                         artifact_sha256=hashlib.sha256(artifact.read_bytes()).hexdigest()))
    if artifacts[0].read_bytes() != artifacts[1].read_bytes():
        raise ValueError('final compiler snapshots are not byte-identical')
    quality = output / 'quality-ryu'
    command = [sys.executable, str(Path(__file__).with_name('qualify_real_rust_compiler.py')),
               '--binary', str(args.binary.resolve()), '--native', str(args.native.resolve()),
               '--prepare', str(args.prepare.resolve()), '--source', str(source), '--oracle', str(args.oracle.resolve()),
               '--output', str(quality), '--artifact', str(artifacts[0])]
    with (output / 'quality.log').open('x') as log:
        subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, check=True)
    report = json.loads((quality / 'compiler-report.json').read_text())
    if report['metrics']['false_positive']:
        raise ValueError('final compiler control has false local targets')
    checks = dict(status='completed', identical_artifact_bytes=True, definition_parity_with_timed_cohort=True,
                  runs=runs, timing_cohort=False, quality_command=command,
                  native_mcp_parity_sites=report['parity_sites'])
    (output / 'checks.json').write_text(json.dumps(checks, indent=2) + '\n')
    print(json.dumps(dict(status='completed', identical_artifact_bytes=True,
                          native_mcp_parity_sites=report['parity_sites'])), flush=True)


if __name__ == '__main__':
    main()
