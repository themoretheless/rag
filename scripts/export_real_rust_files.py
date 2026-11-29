#!/usr/bin/env python3
"""Audit measured peers' Rust file coverage before comparing elapsed times."""
import argparse,json,os
from pathlib import Path
from export_real_rust_peers import run,table


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('root',type=Path);p.add_argument('peers',type=Path)
    a=p.parse_args();root=a.root.resolve();peers=a.peers.resolve();report={}
    for name in ('itoa','ryu','memchr'):
        source=root/'sources'/name;expected={str(p.relative_to(source)) for p in source.rglob('*.rs') if not any(v in {'.git','.gitnexus','.ragraf','target'} for v in p.parts)}
        env=dict(os.environ,CBM_CACHE_DIR=str(root/'cbm-cache'))
        value=run([str(peers/'codebase-memory-mcp'),'cli','query_graph','--project','real-'+name,'--query','MATCH (f:File) RETURN f.file_path','--format','json','--max-rows','99998'],env,root/('cbm-'+name+'-files'))
        assert not value.get('has_more') and value['returned']==value['total']
        cbm={r[0] for r in value['rows'] if isinstance(r[0],str) and r[0].endswith('.rs')}
        env=dict(os.environ,GITNEXUS_HOME=str(root/'gitnexus-home'))
        value=run(['node',str(peers/'gitnexus/gitnexus/dist/cli/index.js'),'cypher','-r',name,'--limit','99998','MATCH (f:File) RETURN f.filePath'],env,root/('gitnexus-'+name+'-files'))
        gn={r[0] for r in table(value) if r[0].endswith('.rs')}
        graph=json.loads((root/f'ragraf-{name}/graph.json').read_text());ragraf={r['path'] for r in graph['nodes'] if r['kind']=='file' and r.get('path','').endswith('.rs')}
        report[name]=dict(expected_rust_files=sorted(expected),tools={tool:dict(indexed_rust_files=sorted(files),missing=sorted(expected-files),extra=sorted(files-expected)) for tool,files in [('cbm',cbm),('gitnexus',gn),('ragraf',ragraf)]})
        print(name,len(expected),{tool:len(files) for tool,files in [('cbm',cbm),('gitnexus',gn),('ragraf',ragraf)]},flush=True)
    with (root/'file-coverage.json').open('x') as out:json.dump(report,out,indent=2);out.write('\n')


if __name__=='__main__':main()
