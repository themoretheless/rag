#!/usr/bin/env python3
"""Compare AST/compiler MCP candidates against six independent definition anchors."""
import argparse
import json
from pathlib import Path
import tempfile
from mcp_smoke_client import McpClient


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('binary', type=Path)
    p.add_argument('artifact', type=Path)
    p.add_argument('labels', type=Path)
    p.add_argument('output', type=Path)
    a = p.parse_args()
    capture = json.loads(a.artifact.read_text())
    source = Path(capture['root'])
    labels = json.loads(a.labels.read_text())['cases']
    with tempfile.TemporaryDirectory(prefix='rag-compiler-labels-', dir=source.parent) as directory:
        with McpClient(a.binary, directory, source.parent) as c:
            for name in capture['files']:
                c.call('ingest_file', dict(path=str(source / name), wing='fixture'))
            runs = []
            for phase in ('ast', 'compiler'):
                if phase == 'compiler':
                    c.call('ingest_file', dict(path=str(a.artifact.resolve()), wing='fixture'))
                indexed = c.call('index_code', {})
                symbols = c.call('symbol', dict(project='fixture', limit=500))
                by_id = {s['id']: s for s in symbols['items']}
                cases = []
                for label in labels:
                    result = c.call('callees', dict(project='fixture', path=str(source / 'src/lib.rs'), symbol=label['caller'], limit=100))
                    found = [e for e in result['items'] if e['reference']['expression'] == label['expression']]
                    assert len(found) == 1, (label, result)
                    targets = [by_id[i] for i in found[0]['candidates']]
                    lines = sorted(t['start_line'] for t in targets)
                    cases.append(dict(label=label, edge=found[0], targets=targets,
                                      exact=lines == [label['definition_line_one_based']],
                                      wrong_targets=[t for t in targets if t['start_line'] != label['definition_line_one_based']]))
                runs.append(dict(phase=phase, indexed=indexed, cases=cases,
                                 exact=sum(x['exact'] for x in cases), wrong_targets=sum(len(x['wrong_targets']) for x in cases),
                                 status=c.call('index_status', dict(project='fixture'))))
    with a.output.open('x') as out:
        json.dump(dict(labels=6, runs=runs, representative=False), out, indent=2)
        out.write('\n')
    print(json.dumps([{k: r[k] for k in ('phase', 'exact', 'wrong_targets')} for r in runs]))


if __name__ == '__main__':
    main()
