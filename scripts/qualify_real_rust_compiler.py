#!/usr/bin/env python3
"""Frozen-label real-repository AST/compiler qualification with native/MCP parity."""
import argparse
import collections
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from mcp_smoke_client import McpClient
from qualify_rust_corpus import evaluate, site


class LongClient(McpClient):
    def request(self, method, params, timeout=600, expect_error=False):
        return super().request(method, params, timeout=timeout, expect_error=expect_error)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('binary','native','prepare','source','oracle','output'):
        p.add_argument('--'+name,type=Path,required=True)
    p.add_argument('--artifact',type=Path)
    args=p.parse_args()
    source=args.source.resolve();args.output.mkdir(exist_ok=False,parents=True)
    # The compiler already captured its exact input recipe. Do not walk live
    # peer index/cache trees while those tools rotate their own generated state.
    if args.artifact:
        artifact=json.loads(args.artifact.read_text());assert artifact['root']==str(source)
        prepared=dict(files=artifact['files'])
    else:
        names={}
        for directory,dirs,files in os.walk(source):
            dirs[:]=[d for d in dirs if d not in {'.git','.gitnexus','.ragraf','.rag','target','node_modules'}]
            for name in files:
                path=Path(directory)/name;rel=path.relative_to(source).as_posix()
                if name.endswith('.rs') or name in {'Cargo.toml','Cargo.lock','rust-toolchain.toml'} or rel.endswith('.cargo/config.toml'):
                    assert not path.is_symlink();names[rel]=None
        prepared=dict(files=names)
    extra_roots=[args.artifact.resolve().parent] if args.artifact else []
    oracle=json.loads(args.oracle.read_text())
    before={name:hashlib.sha256((source/name).read_bytes()).hexdigest() for name in prepared['files']}
    runs=[]
    with tempfile.TemporaryDirectory(prefix='rag-code-quality-') as directory:
        root=Path(directory).resolve();(root/'.qualification-owned').write_text('rag code quality temporary store\n')
        with LongClient(args.binary,root,source.parent.parent,extra_ingest_roots=extra_roots) as client:
            begin=time.monotonic()
            for name in prepared['files']:
                client.call('ingest_file',dict(path=str(source/name),wing='corpus'))
            indexed=client.call('index_code',{})
            ingest_index_seconds=time.monotonic()-begin
        for mode in ('ast','compiler') if args.artifact else ('ast',):
            if mode=='compiler':
                with LongClient(args.binary,root,source.parent.parent,extra_ingest_roots=extra_roots) as client:
                    client.call('ingest_file',dict(path=str(args.artifact.resolve()),wing='corpus'))
                    indexed=client.call('index_code',{})
            native_path=args.output/(mode+'-native.json')
            subprocess.run([str(args.native.resolve()),str(root),str(native_path)],check=True)
            native=json.loads(native_path.read_text());scored=evaluate(native,oracle,source);symbols=scored.pop('symbols')
            expected_by_site={(c['path'],*c['range'][:2]): c['observed_candidates'] for c in scored['cases']}
            observed=collections.defaultdict(set);requests=[]
            paths=sorted({s['path'] for s in symbols.values()})
            with LongClient(args.binary,root,source.parent.parent,extra_ingest_roots=extra_roots) as client:
                for path in paths:
                    params=dict(project='corpus',path=path,reference_mode='bound',limit=500)
                    result=client.call('references',params);requests.append(dict(params=params,total=result['total'],truncated=result['truncated']))
                    results=[result]
                    if result['truncated']:
                        results=[]
                        for target in sorted(i for i,s in symbols.items() if s['path']==path):
                            params=dict(project='corpus',symbol=target,reference_mode='bound',limit=500)
                            result=client.call('references',params);assert not result['truncated'],params
                            requests.append(dict(params=params,total=result['total'],truncated=False));results.append(result)
                    for result in results:
                        for ref in result['items']:
                            observed[(str(Path(ref['path']).relative_to(source)),ref['line']-1,ref['column']-1)].update(ref['candidates'])
                status=client.call('index_status',dict(project='corpus'))
                if mode=='compiler':
                    admitted=status['capabilities']['rust_compiler']['artifacts']
                    assert len(admitted)==1 and admitted[0]['status']=='applied' and admitted[0]['accepted_sites']>0,admitted
            for key,expected in expected_by_site.items():assert sorted(observed[key])==expected,(mode,key,expected,observed[key])
            # Retain actual MCP candidates so the report auditor can recheck
            # parity, rather than trusting the summary's success boolean.
            parity=[dict(path=key[0],line=key[1],column=key[2],candidates=sorted(observed[key]))
                    for key in sorted(expected_by_site)]
            (args.output/(mode+'-parity.json')).write_text(json.dumps(parity,indent=2)+'\n')
            (args.output/(mode+'-scored.json')).write_text(json.dumps(scored,indent=2)+'\n')
            report=dict(mode=mode,metrics=scored['metrics'],metrics_by_syntax=scored['metrics_by_syntax'],parity_sites=len(expected_by_site),
                        native_mcp_parity=True,indexed=indexed,status=status,requests=requests)
            (args.output/(mode+'-report.json')).write_text(json.dumps(report,indent=2)+'\n');runs.append(report)
            print(json.dumps(dict(mode=mode,metrics=report['metrics'],parity_sites=len(expected_by_site))),flush=True)
    assert before=={name:hashlib.sha256((source/name).read_bytes()).hexdigest() for name in prepared['files']}
    (args.output/'summary.json').write_text(json.dumps(dict(runs=runs,inputs=before,source=str(source),oracle=str(args.oracle),
        binary_sha256=hashlib.sha256(args.binary.read_bytes()).hexdigest(),native_sha256=hashlib.sha256(args.native.read_bytes()).hexdigest(),
        ingest_index_seconds_diagnostic=ingest_index_seconds,production_database_touched=False,
        oracle_independent_of_rust_analyzer=False,limitation='Frozen SCIP correspondence; same provider family as compiler snapshot, not independent compiler truth.'),indent=2)+'\n')


if __name__=='__main__':main()
