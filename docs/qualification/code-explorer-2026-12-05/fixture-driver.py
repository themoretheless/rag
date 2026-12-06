import sys,subprocess,json,time,signal,os
from pathlib import Path
repo=Path('/Users/themoretheless/Documents/Sources/rag');sys.path.insert(0,str(repo/'scripts'))
from mcp_smoke_client import McpClient
root=Path('/tmp/rag-code-explorer-root-20261205.txt').read_text();root=Path(root).resolve();(root/'pid.txt').write_text(str(os.getpid()))
lib=root/'src/lib.rs'
base=lib.read_text()+'\n#[cfg(test)] mod tests { use super::*; #[test] fn checkout_test(){checkout();} }\n'
lib.write_text(base)
subprocess.run(['git','-C',str(root),'init','-q'],check=True)
subprocess.run(['git','-C',str(root),'add','Cargo.toml','src'],check=True)
subprocess.run(['git','-C',str(root),'-c','user.name=Fixture','-c','user.email=fixture@example.invalid','-c','commit.gpgsign=false','-c','core.hooksPath=','commit','-qm','baseline'],check=True)
lib.write_text(base.replace('fn charge(){account::validate();account::save();}', 'fn charge()->bool{account::validate();account::save();true}'))
original=subprocess.Popen
binary=(repo/'target/debug/rag-mcp').resolve()
def start(*args,**kwargs):
 if Path(args[0][0]).resolve()==binary:
  kwargs['env']=dict(kwargs['env'],RAG_HTTP_BIND='127.0.0.1:17432')
 return original(*args,**kwargs)
subprocess.Popen=start
client=McpClient(binary,root/'store',root)
subprocess.Popen=original
client.__enter__()
signal.signal(signal.SIGTERM,lambda *args:sys.exit(0))
try:
 for path in [root/'Cargo.toml',*sorted((root/'src').glob('*.rs'))]:client.call('ingest_file',dict(path=str(path),wing='explorer-demo',room='src'))
 report=client.call('index_code',{});(root/'index.json').write_text(json.dumps(report,indent=2))
 (root/'ready').write_text('ready\n');print(root,flush=True)
 for _ in range(180):time.sleep(5)
finally:client.__exit__(None,None,None)
