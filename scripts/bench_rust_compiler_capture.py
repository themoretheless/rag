#!/usr/bin/env python3
"""Paired fresh-process LSP capture timing with exact definition-answer parity.

Source root contains itoa/ryu/memchr and output must be a new directory. The
reference library fixtures and optimized helpers are prepared separately.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import time
from bench_real_rust_peers import environment


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('sources', 'output', 'prepare', 'rust-analyzer'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--toolchain', default='nightly')
    parser.add_argument('--repeats', type=int, default=3)
    parser.add_argument('--windows', type=int, nargs='+', default=[1, 16])
    parser.add_argument('--allow-build-scripts', action='store_true',
                        help='explicitly allow Cargo build.rs checks in every capture')
    args = parser.parse_args()
    if args.repeats < 1 or any(not 1 <= w <= 64 for w in args.windows):
        parser.error('positive repeats and request windows in 1..64 required')
    output = args.output.resolve()
    output.mkdir(exist_ok=False, parents=True)
    capture = Path(__file__).with_name('capture_rust_compiler.py')
    runs = []
    baseline = {}
    for repeat in range(args.repeats):
        names = ('itoa', 'ryu', 'memchr') if repeat % 2 == 0 else ('memchr', 'ryu', 'itoa')
        for name in names:
            windows = args.windows if repeat % 2 == 0 else list(reversed(args.windows))
            for window in windows:
                label = f'{name}-{repeat}-w{window}'
                artifact = output / (label + '.rust-semantics.json')
                command = [sys.executable, str(capture), str((args.sources / name).resolve()), str(artifact),
                    '--prepare-binary', str(args.prepare.resolve()), '--rust-analyzer', str(args.rust_analyzer.resolve()),
                    '--toolchain', args.toolchain, '--timeout', '600', '--prepare-timeout', '240',
                    '--request-window', str(window), '--syntax-cache', '128' if window == 1 else '512']
                if args.allow_build_scripts:
                    command.append('--allow-build-scripts')
                environment_before = environment()
                started = time.monotonic()
                with (output / (label + '.stdout')).open('x') as stdout, (output / (label + '.stderr')).open('x') as stderr:
                    result = subprocess.run(command, stdout=stdout, stderr=stderr)
                if result.returncode:
                    raise RuntimeError(f'{label} failed; inspect stderr')
                elapsed = time.monotonic() - started
                environment_after = environment()
                value = json.loads(artifact.read_text())
                identity = {k: value[k] for k in ('root', 'files', 'sites', 'configuration', 'cargo_options', 'provider_sha256')}
                baseline.setdefault(name, identity)
                if identity != baseline[name]:
                    raise AssertionError(f'{label}: source/configuration/definition answers changed')
                stages = json.loads((output / (label + '.stdout')).read_text())
                run = dict(repo=name, repeat=repeat, window=window, elapsed=elapsed, environment_before=environment_before, environment_after=environment_after,
                    stages=stages, definition_parity=True, command=command,
                    artifact_sha256=hashlib.sha256(artifact.read_bytes()).hexdigest())
                runs.append(run)
                (output / 'runs.json').write_text(json.dumps(dict(runs=runs,
                    performance_qualified=False, scope='Fresh LSP/mirror; OS caches not flushed; window1/LRU128 versus window16/LRU512'), indent=2) + '\n')
                print(label, json.dumps(stages), flush=True)


if __name__ == '__main__':
    main()
