#!/usr/bin/env python3
"""Real MCP qualification: multi-unit Cargo workspace maps plus dyn-dispatch honesty.

A two-member Cargo workspace (renamed path dependency `core = { path = "../core",
package = "core-lib" }`) is ingested through the actual MCP surface. The run proves
what the multi-unit graph does today and records the boundary it does not cross:
cross-unit static calls may bind with source-backed evidence, a foreign duplicate
outside the project never binds, and a `&dyn Trait` call is never labelled proven
runtime dispatch."""
import argparse
import json
from pathlib import Path
import tempfile
from mcp_smoke_client import McpClient

WORKSPACE_TOML = '[workspace]\nmembers = ["core", "app"]\nresolver = "2"\n'
CORE_TOML = '[package]\nname = "core-lib"\nversion = "0.1.0"\nedition = "2021"\n'
APP_TOML = (
    '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n\n'
    '[dependencies]\ncore = { path = "../core", package = "core-lib" }\n'
)
CORE_LIB = (
    'pub fn shared() -> u8 { 7 }\n'
    'pub trait Greeter { fn greet(&self) -> u8; }\n'
    'pub struct Loud;\n'
    'impl Greeter for Loud { fn greet(&self) -> u8 { 1 } }\n'
)
APP_MAIN = (
    'fn main() {\n'
    '    let _v = core::shared();\n'
    '    let g: &dyn core::Greeter = &core::Loud;\n'
    '    let _w = g.greet();\n'
    '}\n'
)
FOREIGN = 'pub fn shared() -> u8 { 9 }\npub fn foreign_main() { let _ = shared(); }\n'


def proven_flags(value, path=''):
    """Collect JSON paths where any *proven* key is true (there must be none)."""
    flags = []
    if isinstance(value, dict):
        for key, item in value.items():
            if 'proven' in key and item is True:
                flags.append(path + key)
            flags.extend(proven_flags(item, path + key + '.'))
    elif isinstance(value, list):
        for index, item in enumerate(value):
            flags.extend(proven_flags(item, path + str(index) + '.'))
    return flags


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--binary', type=Path, default=Path('target/debug/rag-mcp'))
    p.add_argument('--output', type=Path, required=True)
    args = p.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix='rag-multi-unit-') as temporary:
        root = Path(temporary).resolve()
        db = root / 'db'
        db.mkdir()
        ws = root / 'ws'
        (ws / 'core/src').mkdir(parents=True)
        (ws / 'app/src').mkdir(parents=True)
        (ws / 'Cargo.toml').write_text(WORKSPACE_TOML)
        (ws / 'core/Cargo.toml').write_text(CORE_TOML)
        (ws / 'core/src/lib.rs').write_text(CORE_LIB)
        (ws / 'app/Cargo.toml').write_text(APP_TOML)
        (ws / 'app/src/main.rs').write_text(APP_MAIN)
        foreign = root / 'foreign.rs'
        foreign.write_text(FOREIGN)
        results = {}
        with McpClient(args.binary.resolve(), db, root) as c:
            for path in [
                ws / 'Cargo.toml',
                ws / 'core/Cargo.toml',
                ws / 'core/src/lib.rs',
                ws / 'app/Cargo.toml',
                ws / 'app/src/main.rs',
            ]:
                c.call('ingest_file', dict(path=str(path), wing='ws'))
            c.call('ingest_file', dict(path=str(foreign), wing='other'))
            c.call('index_code', {})

            # 1. Cross-unit static call through a renamed path dependency.
            r = c.call('callers', dict(symbol='shared', project='ws'))
            results['cross_unit_callers'] = r
            items = r['items']
            cross = [i for i in items if i['reference']['path'].endswith('app/src/main.rs')]
            assert len(cross) == 1, items
            assert cross[0]['resolution'] == 'resolved_static', cross
            assert cross[0]['reference']['content_hash'], cross
            assert cross[0]['reference']['line'] >= 1, cross
            assert not any(
                i['reference']['path'].endswith('foreign.rs') for i in items
            ), items

            # 2. Unscoped the seed is ambiguous across projects; the response
            # still carries only conservative static bindings.
            r = c.call('callers', dict(symbol='shared'))
            results['unscoped_callers'] = r
            assert r['resolution'] == 'conservative_static_bindings', r
            assert not proven_flags(r), r

            # 3. dyn-Trait call: candidate static targets may be reported, but
            # nothing is labelled proven runtime/compiler dispatch.
            r = c.call('callers', dict(symbol='greet', project='ws'))
            results['dyn_dispatch_callers'] = r
            assert r['resolution'] == 'conservative_static_bindings', r
            assert not proven_flags(r), r

            # 4. Execution map from the bin entry stays source-backed and
            # explicitly unproven as runtime execution.
            r = c.call('repo_map', dict(view='execution', project='ws', symbol='main'))
            results['execution_map'] = r
            assert r['runtime_execution_proven'] is False, r
            assert not proven_flags(r), r

        (args.output / 'result.json').write_text(
            json.dumps(dict(status='passed', mcp=results), indent=2) + '\n'
        )
    print('MULTI_UNIT_MAPS_MCP_PASSED')


if __name__ == '__main__':
    main()
