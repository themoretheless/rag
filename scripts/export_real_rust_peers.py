#!/usr/bin/env python3
"""Read pinned peer CLI graphs, refusing truncated exports; no agent installation."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time


def run(command, env, path):
    start=time.monotonic();result=subprocess.run(command,env=env,capture_output=True,text=True,timeout=180)
    path.with_suffix('.stdout').write_text(result.stdout);path.with_suffix('.stderr').write_text(result.stderr)
    path.with_suffix('.command.json').write_text(json.dumps(dict(command=command,exit_code=result.returncode,seconds=time.monotonic()-start),indent=2))
    assert result.returncode==0,(command,result.stderr)
    return json.JSONDecoder().raw_decode(result.stdout[result.stdout.index('{'):])[0]


def table(value):
    lines=value['markdown'].splitlines()
    rows=[[c.strip().replace('\\|','|') for c in line.strip().strip('|').split('|')] for line in lines[2:] if line.strip()]
    assert len(rows)==value['row_count'],(len(rows),value['row_count'])
    return rows


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root',type=Path);parser.add_argument('peers',type=Path)
    args=parser.parse_args();root=args.root.resolve();peers=args.peers.resolve()
    for name in ('itoa','ryu','memchr'):
        cbmenv=dict(os.environ,CBM_CACHE_DIR=str(root/'cbm-cache'))
        command=[str(peers/'codebase-memory-mcp'),'cli','query_graph','--project','real-'+name,'--format','json','--max-rows','99998','--max-output-tokens','2000000','--query',
                 "MATCH (a)-[r:CALLS]->(b) WHERE a.file_path STARTS WITH 'src/' RETURN a.file_path,a.start_line,a.name,b.file_path,b.start_line,b.name,r"]
        graph=run(command,cbmenv,root/('cbm-'+name+'-calls'))
        assert not graph.get('has_more') and graph['returned']==graph['total'] and not graph.get('truncated'),graph
        (root/('cbm-'+name+'-graph.json')).write_text(json.dumps(graph,indent=2))
        env=dict(os.environ,GITNEXUS_HOME=str(root/'gitnexus-home'))
        command=['node',str(peers/'gitnexus/gitnexus/dist/cli/index.js'),'cypher','-r',name,'--limit','99998']
        query="MATCH (a)-[r:CodeRelation]->(b) WHERE r.type = 'CALLS' AND a.filePath STARTS WITH 'src/' "
        count=run(command+[query+'RETURN count(r) AS edges'],env,root/('gitnexus-'+name+'-count'))
        total=int(table(count)[0][0])
        value=run(command+[query+'RETURN a.filePath,a.startLine,a.name,b.filePath,b.startLine,b.name'],env,root/('gitnexus-'+name+'-calls'))
        rows=table(value);assert len(rows)==total,(name,len(rows),total)
        (root/('gitnexus-'+name+'-graph.json')).write_text(json.dumps(dict(rows=rows,complete=True,total=total,integrity=value.get('graph_integrity')),indent=2))
        print(name,len(graph['rows']),len(rows),flush=True)


if __name__=='__main__':main()
