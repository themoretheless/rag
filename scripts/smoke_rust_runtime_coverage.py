#!/usr/bin/env python3
"""Actual Rust test/LLVM profile -> source-pinned artifact -> real stdio MCP selection."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
from mcp_smoke_client import McpClient


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',type=Path,default=Path('target/debug/rag-mcp'))
    parser.add_argument('--collector',type=Path,default=Path('target/debug/rag-rust-coverage'))
    parser.add_argument('--toolchain',default='stable')
    parser.add_argument('--output',type=Path,required=True)
    args=parser.parse_args();args.output.mkdir(parents=True,exist_ok=False)
    sysroot=Path(subprocess.check_output(['rustup','run',args.toolchain,'rustc','--print','sysroot'],text=True).strip())
    host=next(line.split(': ',1)[1] for line in subprocess.check_output(['rustup','run',args.toolchain,'rustc','-vV'],text=True).splitlines() if line.startswith('host: '))
    llvm=sysroot/'lib/rustlib'/host/'bin'
    fixture=Path(__file__).resolve().parent.parent/'tests/fixtures/code-intelligence/rust-runtime-coverage'
    binary=args.binary.resolve();collector=args.collector.resolve()
    with tempfile.TemporaryDirectory(prefix='rag-runtime-coverage-') as temporary:
        root=Path(temporary).resolve();source=root/'source';shutil.copytree(fixture,source)
        output=root/'observed'
        command=[str(collector),str(source),str(output),'--llvm-profdata',str(llvm/'llvm-profdata'),'--llvm-cov',str(llvm/'llvm-cov'),'--toolchain',args.toolchain]
        with (args.output/'collector.stdout').open('x') as out,(args.output/'collector.stderr').open('x') as err:
            subprocess.run(command,stdout=out,stderr=err,check=True,timeout=300)
        artifact=output/'coverage.rust-coverage.json';captured=json.loads(artifact.read_text());assert len(captured['tests'])==2
        observations={}
        db=root/'db';db.mkdir()
        with McpClient(binary,db,root) as client:
            for name in captured['files']:client.call('ingest_file',dict(path=str(source/name),wing='coverage'))
            client.call('ingest_file',dict(path=str(artifact),wing='coverage'));client.call('index_code',{})
            for seed,expected in [('left','covers_left'),('right','covers_right')]:
                result=client.call('affected_tests',dict(symbols=[seed],project='coverage',relations='calls'))
                assert result['runtime_coverage_measured'],result
                assert [x['symbol']['name'] for x in result['runtime_coverage']['items']]==[expected],result
                assert result['safe_to_skip_unlisted_tests'] is False
                assert result['runtime_coverage']['items'][0]['observed_run']['exit_code']==0
                if seed=='left':assert result['items']==[], 'indirect function-pointer dispatch must not be invented as a static call'
                observations[seed]=result
            original=(source/'src/lib.rs').read_text();(source/'src/lib.rs').write_text(original+'// changed source\n')
            client.call('ingest_file',dict(path=str(source/'src/lib.rs'),wing='coverage'));client.call('index_code',{})
            stale=client.call('affected_tests',dict(symbols=['left'],project='coverage'))
            assert stale['runtime_coverage_measured'] is False and stale['runtime_coverage']['fallback_required'],stale
            (source/'src/lib.rs').write_text(original);client.call('ingest_file',dict(path=str(source/'src/lib.rs'),wing='coverage'));client.call('index_code',{})
            restored=client.call('affected_tests',dict(symbols=['left'],project='coverage'));assert restored['runtime_coverage_measured'],restored
            disabled=client.call('affected_tests',dict(symbols=['left'],project='coverage',include_runtime_coverage=False));assert disabled['runtime_coverage_measured'] is False and 'runtime_coverage' not in disabled
            observations.update(stale=stale,restored=restored,disabled=disabled)
        shutil.copytree(output,args.output/'collector-evidence',ignore=shutil.ignore_patterns('target','mirror'))
        (args.output/'result.json').write_text(json.dumps(dict(status='passed',actual_test_runs=2,independent_expected_mapping={'left':'covers_left','right':'covers_right'},mcp=observations,command=command),indent=2)+'\n')
    print('RUST_RUNTIME_COVERAGE_MCP_PASSED')


if __name__=='__main__':main()
