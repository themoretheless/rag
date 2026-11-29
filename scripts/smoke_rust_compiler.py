#!/usr/bin/env python3
"""Qualify a real source-pinned rust-analyzer capture over isolated stdio MCP."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile

from mcp_smoke_client import McpClient


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('artifact', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    artifact = args.artifact.resolve()
    captured = json.loads(artifact.read_text())
    source = Path(captured['root']).resolve()
    rust = source / 'src/lib.rs'
    original = rust.read_text()
    assert 'let Holder { inner }=holder; inner.save()' in original
    assert not args.output.exists()
    with tempfile.TemporaryDirectory(prefix='rag-compiler-mcp-', dir=source.parent) as temporary:
        with McpClient(args.binary, Path(temporary), source.parent) as client:
            for path in captured['files']:
                client.call('ingest_file', dict(path=str(source / path), wing='fixture'))
            baseline = client.call('index_code', {})
            def calls():
                return client.call('callees', dict(project='fixture', path=str(rust), symbol='run', limit=100))
            before = calls()
            assert before['matched_symbols'] == 1 and len(before['items']) == 1, before
            assert not before['items'][0]['candidates'], before
            client.call('ingest_file', dict(path=str(artifact), wing='fixture'))
            indexed = client.call('index_code', {})
            after = calls()
            edge = after['items'][0]
            assert edge['provenance'] == 'compiler_snapshot' and len(edge['candidates']) == 1, after
            symbols = client.call('symbol', dict(project='fixture', limit=100))
            target = next(s for s in symbols['items'] if s['id'] == edge['candidates'][0])
            assert target['qualified_name'] == 'User::save' and target['path'] == str(rust), target
            status = client.call('index_status', dict(project='fixture'))
            report = status['capabilities']['rust_compiler']
            assert report['artifacts'][0]['status'] == 'applied', report
            assert not report['queries_execute_compiler'] and not report['runtime_dispatch_verified'], report
            warm = client.call('index_code', {})
            assert not warm['revision_created'] and warm['index_revision'] == indexed['index_revision'], warm
            try:
                rust.write_text(original.replace('{7}', '{8}'))
                client.call('ingest_file', dict(path=str(rust), wing='fixture'))
                stale = calls()
                assert stale['stale_documents'] and not any(e['candidates'] for e in stale['items']), stale
                refreshed = client.call('index_code', {})
                rejected = client.call('index_status', dict(project='fixture'))['capabilities']['rust_compiler']
                assert rejected['artifacts'][0]['status'] == 'rejected', rejected
                assert not calls()['items'][0]['candidates']
                diff = client.call('diff', dict(project='fixture', before=indexed['index_revision'], after=refreshed['index_revision']))
                assert diff['edges_removed_total'] >= 1, diff
                rust.write_text(original)
                client.call('ingest_file', dict(path=str(rust), wing='fixture'))
                restored = client.call('index_code', {})
                assert calls()['items'][0]['provenance'] == 'compiler_snapshot'
            finally:
                rust.write_text(original)
    result = dict(status='passed', binary_sha256=hashlib.sha256(args.binary.read_bytes()).hexdigest(),
                  artifact_sha256=hashlib.sha256(artifact.read_bytes()).hexdigest(),
                  checks=['AST_unresolved', 'real_LSP_target', 'source_anchor', 'compiler_provenance',
                          'warm_noop', 'stale_query_guard', 'changed_input_rejection', 'immutable_edge_diff', 'hash_restoration'],
                  baseline=baseline, before=before, indexed=indexed, after=after, target=target,
                  compiler_status=report, warm=warm, stale=stale, rejected=rejected, diff=diff, restored=restored,
                  production_database_touched=False)
    with args.output.open('x') as output:
        json.dump(result, output, indent=2)
        output.write('\n')
    print(json.dumps(dict(status='passed', checks=result['checks'])))


if __name__ == '__main__':
    main()
