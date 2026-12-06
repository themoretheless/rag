#!/usr/bin/env python3
"""Fresh exact-toolchain THIR/source correspondence for pinned common Rust cohort."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time
import tomllib
from audit_rust_thir_cohort import audit
from capture_rust_compiler import prepare_excluded_targets, validate_configuration


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--sources', type=Path, required=True)
    p.add_argument('--captures', type=Path, required=True)
    p.add_argument('--baseline', type=Path, required=True)
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--toolchain', required=True)
    p.add_argument('--expected-rustc-sha256', required=True)
    p.add_argument('--timeout', type=int, default=600)
    args = p.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    compiler = Path(subprocess.check_output(['rustup', 'which', '--toolchain', args.toolchain, 'rustc'], text=True).strip())
    if sha(compiler) != args.expected_rustc_sha256:
        raise ValueError('Compiler does not match historical pinned compiler')
    env = dict(os.environ)
    for key in ('RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER',
                'CARGO_BUILD_TARGET', 'CARGO_TARGET_DIR'):
        env.pop(key, None)
    env.update(RUSTUP_TOOLCHAIN=args.toolchain, CARGO_BUILD_JOBS='1')
    pinned_inventory = json.loads((args.baseline / 'library-inputs.json').read_text())
    results = {}
    for name in ('itoa', 'ryu', 'memchr'):
        run = args.output / name
        run.mkdir()
        capture = json.loads((args.captures / f'{name}.rust-semantics.json').read_text())
        original = args.sources / name
        before = {str(f.relative_to(original)): sha(f) for f in original.rglob('*') if f.is_file()}
        if before != pinned_inventory[name]:
            raise ValueError('Source inventory differs from historical SHA256 pins')
        mirror = (run / 'source').resolve()
        shutil.copytree(original, mirror)
        placeholders = prepare_excluded_targets(mirror)
        target = run.resolve() / 'target'
        env['CARGO_TARGET_DIR'] = str(target)
        commands = []
        def command(extra, label):
            cmd = ['cargo', 'rustc', '--offline', '--lib', *capture['cargo_options'], '--', *extra]
            started = time.monotonic()
            with (run / f'{label}.stdout').open('wb') as out, (run / f'{label}.stderr').open('wb') as err:
                result = subprocess.run(cmd, cwd=mirror, env=env, stdout=out, stderr=err, timeout=args.timeout)
            commands.append(dict(command=cmd, exit_code=result.returncode,
                                 wall_seconds=time.monotonic() - started, performance_measurement=False))
            if result.returncode:
                raise ValueError(f'{name} {label} failed, retained logs')
            return run / f'{label}.stdout'
        try:
            cfg_path = command(['--print', 'cfg'], 'cfg')
            cfg = cfg_path.read_text().splitlines()
            validate_configuration(capture['configuration'], cfg)
            # validate_configuration checks asserted values; assert feature values too.
            actual_features = sorted(json.loads(x.split('=', 1)[1]) for x in cfg if x.startswith('feature='))
            manifest = tomllib.loads((original / 'Cargo.toml').read_text())
            feature_table = manifest.get('features', {})
            selected = set(capture['configuration']['features'])
            if capture['configuration']['default_features'] and 'default' in feature_table:
                selected.add('default')
            pending = list(selected)
            while pending:
                feature = pending.pop()
                for included in feature_table.get(feature, []):
                    if included.startswith('dep:') or '/' in included:
                        raise ValueError('Dependency feature activation is outside this bounded cfg audit')
                    if included not in selected:
                        selected.add(included)
                        pending.append(included)
            wanted_features = sorted(selected)
            if actual_features != wanted_features:
                raise ValueError('actual Cargo features disagree with capture')
            expected_cfg = set(capture['capture']['compiler_cfg'])
            expected_cfg.update((capture['capture'].get('build_script') or {}).get('cfgs', []))
            expected_cfg.update('feature=' + json.dumps(feature) for feature in wanted_features)
            if set(cfg) != expected_cfg:
                raise ValueError('actual Cargo cfg differs from pinned compiler/build/feature context')
            dump = command(['-Zunpretty=thir-tree'], 'thir')
            if dump.stat().st_size > 256 * 1024 * 1024:
                raise ValueError('THIR dump exceeds bounded 256MiB audit input')
            if sha(compiler) != args.expected_rustc_sha256:
                raise ValueError('Compiler changed during audit')
            result = audit(original, args.baseline / 'common-cohort' / f'{name}.json', dump)
            result.update(configuration_verified=True, compiler_sha256=sha(compiler),
                          toolchain=args.toolchain, actual_cfg=cfg, excluded_target_placeholders=placeholders,
                          source_inventory_sha256=hashlib.sha256(json.dumps(before, sort_keys=True).encode()).hexdigest())
            with gzip.open(run / 'thir.txt.gz', 'wb') as stream:
                stream.write(dump.read_bytes())
            results[name] = result
            (run / 'audit.json').write_text(json.dumps(result, indent=2) + '\n')
            print(name, result['independently_confirmed_pairs'], '/', result['reference_pairs_total'], flush=True)
        except (ValueError, subprocess.TimeoutExpired) as error:
            results[name] = dict(status='not_verified', error=str(error), full_oracle=False)
            (run / 'audit.json').write_text(json.dumps(results[name], indent=2) + '\n')
            print(name, 'NOT_VERIFIED', str(error), flush=True)
        finally:
            (run / 'commands.json').write_text(json.dumps(commands, indent=2) + '\n')
            after = {str(f.relative_to(original)): sha(f) for f in original.rglob('*') if f.is_file()}
            if before != after:
                raise ValueError('Original pinned source mutated')
    summary = dict(contract_version=1, full_oracle=False, runtime_dispatch_proven=False,
                   source='fresh exact-compiler THIR, independently matched by source spans',
                   original_reference_pairs_total=100, original_scip_positive_denominator=570,
                   disabled_positive_labels_retained=18,
                   independently_confirmed_pairs=sum(r.get('independently_confirmed_pairs', 0) for r in results.values()),
                   cases={name: {k: v for k, v in result.items() if k not in ('calls', 'confirmed_pairs')} for name, result in results.items()})
    (args.output / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')


if __name__ == '__main__':
    main()
