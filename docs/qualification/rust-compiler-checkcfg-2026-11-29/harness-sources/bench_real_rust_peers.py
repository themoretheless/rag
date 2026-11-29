#!/usr/bin/env python3
"""Repeated fresh-index and unchanged-source CLI measurements on owned fixtures.

Cold means fresh tool index, not cold OS caches. Records interference rather
than silently claiming an isolated machine. Does not execute source programs.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time


def environment():
    processes=[]
    for line in subprocess.check_output(['ps','-axo','pcpu=,comm='],text=True).splitlines():
        parts=line.strip().split(None,1)
        if len(parts)!=2:continue
        name=Path(parts[1]).name;cpu=float(parts[0])
        if name in {'rustc','cargo','clang','ld','clippy-driver'} or cpu>=25:
            processes.append(dict(name=name,cpu_percent=cpu))
    return dict(processes=processes,quiet=not processes)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('root',type=Path);p.add_argument('peers',type=Path);p.add_argument('--repeats',type=int,default=3)
    p.add_argument('--output',type=Path,help='new output directory; preserves previous measurements')
    args=p.parse_args();root=args.root.resolve();peers=args.peers.resolve();out=args.output.resolve() if args.output else root/'timing-runs';out.mkdir(exist_ok=False)
    assert root.parent == Path('/tmp').resolve() and root.name.startswith('rag-real-comparison-')
    assert (root/'.comparison-owned').read_text() == 'real Rust comparison fixture\n' and (root/'pins.json').is_file()
    runs=[]
    for number in range(args.repeats):
        for name in ('itoa','ryu','memchr'):
            source=root/'sources'/name
            tools=('cbm','gitnexus','ragraf') if number%2==0 else ('ragraf','gitnexus','cbm')
            for tool in tools:
                item=out/f'{number}-{name}-{tool}';item.mkdir()
                state=source/('.gitnexus' if tool=='gitnexus' else '.ragraf')
                if tool in {'gitnexus','ragraf'} and state.exists():state.rename(item/'preceding-index')
                env=dict(os.environ)
                if tool=='cbm':
                    env['CBM_CACHE_DIR']=str(item/'cbm-cache')
                    command=[str(peers/'codebase-memory-mcp'),'cli','index_repository','--repo-path',str(source),'--name',name,'--mode','fast']
                elif tool=='gitnexus':
                    env['GITNEXUS_HOME']=str(item/'gitnexus-home')
                    command=['node',str(peers/'gitnexus/gitnexus/dist/cli/index.js'),'analyze',str(source),'--index-only','--skip-fts','--workers','1']
                else:
                    command=[str(peers/'ragraf-venv/bin/python'),str(root/'run_ragraf.py'),str(source)]
                for phase in ('fresh_index','unchanged'):
                    call=command+[str(item/phase)] if tool=='ragraf' else command
                    before=environment();started=time.monotonic()
                    with (item/(phase+'.stdout')).open('x') as stdout,(item/(phase+'.stderr')).open('x') as stderr:
                        result=subprocess.run(['/usr/bin/time','-l',*call],env=env,stdout=stdout,stderr=stderr,timeout=600)
                    run=dict(tool=tool,repo=name,repeat=number,phase=phase,wall_seconds=time.monotonic()-started,exit_code=result.returncode,
                             command=call,environment_before=before,environment_after=environment(),scope='CLI startup included; /usr/bin/time maximum RSS is child high-water, not aggregate daemon tree memory')
                    runs.append(run);(out/'runs.json').write_text(json.dumps(dict(runs=runs,performance_qualified=False),indent=2))
                    assert result.returncode==0,run
                    print(tool,name,number,phase,round(run['wall_seconds'],3),flush=True)


if __name__=='__main__':main()
