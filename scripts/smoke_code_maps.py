#!/usr/bin/env python3
"""Real MCP source-backed execution/components maps, scope, ambiguity and stale guards."""
import argparse
import json
from pathlib import Path
import tempfile
from mcp_smoke_client import McpClient


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--binary',type=Path,default=Path('target/debug/rag-mcp'))
    p.add_argument('--output',type=Path,required=True)
    args=p.parse_args();args.output.mkdir(parents=True,exist_ok=False)
    with tempfile.TemporaryDirectory(prefix='rag-code-maps-') as temporary:
        root=Path(temporary).resolve();db=root/'db';db.mkdir();source=root/'main.rs';other=root/'other.rs'
        text='pub fn entry(){middle();}\nfn middle(){leaf();}\nfn leaf(){}\nfn island(){}\n'
        source.write_text(text);other.write_text('pub fn entry(){wrong();}\nfn wrong(){}\n')
        results={}
        with McpClient(args.binary.resolve(),db,root) as c:
            c.call('ingest_file',dict(path=str(source),wing='maps'));c.call('ingest_file',dict(path=str(other),wing='other'));c.call('index_code',{})
            results['execution']=c.call('repo_map',dict(view='execution',project='maps',symbol='entry'))
            r=results['execution'];assert {s['name'] for s in r['nodes']}=={'entry','middle','leaf'},r;assert len(r['edges'])==2
            assert all(e['reference']['content_hash'] and e['reference']['line']>=1 for e in r['edges'])
            assert r['runtime_execution_proven'] is False
            results['subsystems']=c.call('repo_map',dict(view='subsystems',project='maps'))
            r=results['subsystems'];assert len(r['components'])==2 and len(r['nodes'])==4,r
            assert r['architecture_verified'] is False
            results['ambiguous']=c.call('repo_map',dict(view='execution',symbol='entry'))
            assert results['ambiguous']['status']=='ambiguous_seed' and not results['ambiguous']['nodes'],results['ambiguous']
            results['limited']=c.call('repo_map',dict(view='execution',project='maps',symbol='entry',max_work=1))
            assert results['limited']['work_exhausted'] and not results['limited']['nodes'],results['limited']
            source.write_text(text+'// changed\n');c.call('ingest_file',dict(path=str(source),wing='maps'))
            results['stale']=c.call('repo_map',dict(view='execution',project='maps'))
            assert not results['stale']['nodes'] and results['stale']['stale_documents_total']==1,results['stale']
            c.call('index_code',{});results['refreshed']=c.call('repo_map',dict(view='execution',project='maps',symbol='entry'))
            assert len(results['refreshed']['nodes'])==3
        (args.output/'result.json').write_text(json.dumps(dict(status='passed',mcp=results),indent=2)+'\n')
    print('CODE_MAPS_MCP_PASSED')


if __name__=='__main__':main()
