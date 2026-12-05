#!/usr/bin/env python3
"""Fail closed before controlled measurements on an overloaded/shared host.

Admission is a prerequisite, never a performance qualification or a benchmark.
No process is stopped and no command-line arguments or environment are recorded.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import time
from bench_real_rust_peers import environment


def admitted(samples, cores, max_load_per_core=0.75):
    return bool(samples) and cores > 0 and all(
        isinstance(sample.get('load_1m'), (int, float))
        and not isinstance(sample['load_1m'], bool)
        and 0 <= sample['load_1m'] <= cores * max_load_per_core
        and sample.get('quiet') is True
        for sample in samples
    )


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--samples',type=int,default=3)
    parser.add_argument('--interval',type=float,default=10)
    args=parser.parse_args()
    if not 1 <= args.samples <= 10 or not 0 <= args.interval <= 30:parser.error('samples1..10 and interval0..30 required')
    if args.output.exists():parser.error('output must be new')
    samples=[]
    started=time.monotonic()
    for index in range(args.samples):
        if index:time.sleep(args.interval)
        sample=environment()
        sample['load_1m']=os.getloadavg()[0] if hasattr(os,'getloadavg') else None
        sample['offset_seconds']=time.monotonic()-started
        samples.append(sample)
    cores=os.cpu_count() or 0
    ready=admitted(samples,cores)
    result=dict(admitted_for_measurement=ready,performance_qualified=False,
        reason='quiet_controls_admitted' if ready else 'host_load_or_competing_processes_reject_controlled_measurement',
        host=dict(system=platform.system(),release=platform.release(),machine=platform.machine(),logical_cores=cores),
        policy=dict(max_load_per_core=0.75,competing_process_policy='compiler/linker present or observed process CPU >=25%; all samples must pass'),
        samples=samples,processes_stopped=False)
    args.output.parent.mkdir(parents=True,exist_ok=True)
    with args.output.open('x') as stream:json.dump(result,stream,indent=2);stream.write('\n')
    print(json.dumps({key:result[key] for key in ['admitted_for_measurement','performance_qualified','reason']}))
    raise SystemExit(0 if ready else 2)


if __name__=='__main__':main()
