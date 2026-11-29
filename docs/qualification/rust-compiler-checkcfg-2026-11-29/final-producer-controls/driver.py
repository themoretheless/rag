import json,subprocess,time,hashlib
from pathlib import Path
root=Path('/tmp/rag-compiler-checkcfg-final-20261129');repo=Path('/Users/themoretheless/Documents/Sources/rag');old=Path('/tmp/rag-real-comparison-library-20261129');release=Path('/tmp/rag-real-release-20261129');start=time.monotonic()
while True:
 try:done=len(json.loads((root/'peer-timing-runs/runs.json').read_text())['runs'])==54
 except (FileNotFoundError,json.JSONDecodeError):done=False
 if done:break
 if time.monotonic()-start>7200:raise TimeoutError('peer timings incomplete')
 time.sleep(3)
d=root/'determinism';d.mkdir();artifacts=[];records=[]
for repeat in range(2):
 artifact=d/(f'ryu-{repeat}.rust-semantics.json');command=['python3',str(repo/'scripts/capture_rust_compiler.py'),str(old/'sources/ryu'),str(artifact),'--prepare-binary',str(release/'target/release/rag-rust-compiler'),'--rust-analyzer','/Users/themoretheless/.rustup/toolchains/stable-aarch64-apple-darwin/bin/rust-analyzer','--toolchain','nightly','--request-window','16','--syntax-cache','512','--timeout','600','--prepare-timeout','240']
 with (d/(f'{repeat}.stdout')).open('x') as out,(d/(f'{repeat}.stderr')).open('x') as err:subprocess.run(command,cwd=repo,stdout=out,stderr=err,check=True)
 value=json.loads(artifact.read_text());baseline=json.loads((root/'ryu-0-w16.rust-semantics.json').read_text())
 assert all(value[k]==baseline[k] for k in ['root','files','sites','configuration','cargo_options','provider_sha256'])
 assert value['capture']['build_script']['root_package']==dict(name='ryu',version='1.0.23',manifest='Cargo.toml')
 assert 'rag-rust-compiler-' not in json.dumps(value['capture']['build_script'])
 artifacts.append(artifact);records.append(dict(command=command,stages=json.loads((d/f'{repeat}.stdout').read_text()),artifact_sha256=hashlib.sha256(artifact.read_bytes()).hexdigest()))
 print('FINAL_PRODUCER_CAPTURE',repeat,'PASSED',flush=True)
assert artifacts[0].read_bytes()==artifacts[1].read_bytes(),'unstable capture bytes'
(d/'checks.json').write_text(json.dumps(dict(identical_artifact_bytes=True,definition_parity_with_timed_cohort=True,runs=records,timing_cohort=False),indent=2)+'\n')
command=['python3',str(repo/'scripts/qualify_real_rust_compiler.py'),'--binary',str(release/'bin/rag-mcp'),'--native','/tmp/rag-rust-compiler-target-20261129/debug/examples/code_quality_capture','--prepare',str(release/'target/release/rag-rust-compiler'),'--source',str(old/'sources/ryu'),'--oracle',str(old/'ryu-oracle.json'),'--output',str(d/'quality-ryu'),'--artifact',str(artifacts[0])]
with (d/'quality.log').open('x') as out:subprocess.run(command,cwd=repo,stdout=out,stderr=subprocess.STDOUT,check=True)
print('FINAL_SOURCE_DETERMINISM_AND_NATIVE_MCP_PASSED',flush=True)
