#!/usr/bin/env python3
"""RAG isolated ingest/index + restarted-MCP unchanged index measurements."""
import argparse
import json
from pathlib import Path
import subprocess
import time
from mcp_smoke_client import McpClient
from bench_real_rust_peers import environment


class LongClient(McpClient):
    def request(self, method, params, timeout=600, expect_error=False):
        return super().request(method, params, timeout=timeout, expect_error=expect_error)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('binary',type=Path);p.add_argument('root',type=Path);p.add_argument('prepare',type=Path)
    p.add_argument('--repeats',type=int,default=3)
    p.add_argument('--output',type=Path,help='new output directory; leaves previous measurements intact')
    p.add_argument('--artifact-dir',type=Path,help='directory of freshly qualified compiler snapshots')
    args=p.parse_args();root=args.root.resolve();out=args.output.resolve() if args.output else root/'rag-timing-runs';out.mkdir(exist_ok=False)
    capture_root=args.artifact_dir.resolve() if args.artifact_dir else root
    extra_roots=[capture_root] if args.artifact_dir else []
    assert root.parent == Path('/tmp').resolve() and root.name.startswith('rag-real-comparison-')
    assert (root/'.comparison-owned').read_text() == 'real Rust comparison fixture\n' and (root/'pins.json').is_file()
    runs=[]
    for number in range(args.repeats):
        names=('itoa','ryu','memchr') if number%2==0 else ('memchr','ryu','itoa')
        for name in names:
            source=root/'sources'/name
            artifact=capture_root/(name+'.rust-semantics.json')
            if name=='memchr':artifact=capture_root/'memchr-retry.rust-semantics.json'
            if artifact.exists():inputs=json.loads(artifact.read_text())['files'];mode='compiler_snapshot'
            else:
                inputs={str(p.relative_to(source)):None for p in source.rglob('*') if p.is_file() and (p.suffix=='.rs' or p.name in {'Cargo.toml','Cargo.lock','rust-toolchain.toml'}) and not any(part in {'.git','.gitnexus','.ragraf','target'} for part in p.parts)}
                mode='AST_fallback_capture_rejected'
            for variant in ('ast','compiler'):
                if variant=='compiler' and not artifact.exists():continue
                item=out/f'{number}-{name}-{variant}';item.mkdir()
                for phase in ('fresh_index','unchanged'):
                    env=environment();start=time.monotonic()
                    with LongClient(args.binary,item,root,extra_ingest_roots=extra_roots) as c:
                        if phase=='fresh_index':
                            for path in inputs:c.call('ingest_file',dict(path=str(source/path),wing='corpus'))
                            if variant=='compiler':c.call('ingest_file',dict(path=str(artifact),wing='corpus'))
                        indexed=c.call('index_code',{})
                    elapsed=time.monotonic()-start
                    validation=None
                    if phase=='fresh_index':
                        with LongClient(args.binary,item,root,extra_ingest_roots=extra_roots) as c:
                            validation=c.call('index_status',dict(project='corpus'))
                        if variant=='compiler':
                            assert validation['capabilities']['rust_compiler']['artifacts'][0]['status']=='applied',validation
                    if phase=='unchanged':assert not indexed['revision_created']
                    run=dict(tool='rag-'+variant,repo=name,repeat=number,phase=phase,wall_seconds=elapsed,indexed=indexed,
                             inputs=len(inputs),validation_outside_timer=validation,compiler_capture_seconds_excluded=True,environment_before=env,environment_after=environment(),
                             scope='CLI-equivalent: MCP startup/shutdown plus native ingest/mock16 embedding/index; warm MCP restarted; no source preparation in timer')
                    runs.append(run);(out/'runs.json').write_text(json.dumps(dict(runs=runs,performance_qualified=False),indent=2))
                    print(name,variant,number,phase,round(elapsed,3),flush=True)


if __name__=='__main__':main()
