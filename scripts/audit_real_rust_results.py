#!/usr/bin/env python3
"""Fail-closed audit of fixed labels, source hashes, native facts and reported parity."""
import argparse,hashlib,json,re
from pathlib import Path
from qualify_rust_corpus import evaluate


def digest(path):return hashlib.sha256(path.read_bytes()).hexdigest()


def audit(root,golden,binary):
    root,golden,binary=(Path(p).resolve() for p in (root,golden,binary))
    report=dict(status='passed',repositories={},baseline_positive=0,compiler_with_fallback_positive=0,
                false_local_targets=0,negative_sites=0,negative_with_observation=0,negative_without_observation=0,
                recovered=0,lost=0,native_mcp_parity_sites=0)
    build=json.loads((binary.parent.parent/'state.json').read_text())
    frozen=Path(build['snapshot'])/'crates/rag-code-intel/src/code_index.rs'
    expected_format=int(re.search(r'INDEX_FORMAT_VERSION: u32 = (\d+)',frozen.read_text())[1])
    report['index_format']=expected_format
    old=json.loads((golden/'triage-after.json').read_text());remaining=[];expected_remaining=[]
    for name in ('itoa','ryu','memchr'):
        source=root/'sources'/name;quality=root/('quality-'+name)
        original=json.loads((golden/f'controlled-{name}-after/report.json').read_text())
        oracle=json.loads((root/(name+'-oracle.json')).read_text())
        assert oracle==json.loads((golden/f'controlled-{name}-after/oracle-labels.json').read_text()),'oracle changed'
        for path,expected in original['input_sha256'].items():assert digest(source/path)==expected,('source changed',name,path)
        summary=json.loads((quality/'summary.json').read_text());assert summary['binary_sha256']==digest(binary),'wrong runtime image'
        scored={}
        for mode in ('ast','compiler'):
            path=quality/(mode+'-native.json')
            if not path.exists():continue
            native=json.loads(path.read_text());recomputed=evaluate(native,oracle,source);recomputed.pop('symbols');recomputed=json.loads(json.dumps(recomputed))
            stored=json.loads((quality/(mode+'-scored.json')).read_text());assert recomputed==stored,'native score drift'
            runtime=json.loads((quality/(mode+'-report.json')).read_text())
            assert runtime['metrics']==recomputed['metrics'] and runtime['native_mcp_parity'] and runtime['parity_sites']==len(oracle['cases']),'invalid parity/metrics'
            assert runtime['status']['versions']['index_format']==expected_format,'unexpected extraction format'
            if mode=='compiler':
                status=native['rust_compiler']['artifacts'];assert len(status)==1 and status[0]['status']=='applied' and status[0]['accepted_sites']>0
            scored[mode]=stored
        assert ('compiler' in scored)==(name!='ryu'),'unsupported backend state hidden'
        before=scored['ast'];after=scored.get('compiler',before)
        report['baseline_positive']+=before['metrics']['true_positive'];report['compiler_with_fallback_positive']+=after['metrics']['true_positive']
        report['native_mcp_parity_sites']+=len(oracle['cases'])
        changes=[]
        for a,b in zip(before['cases'],after['cases']):
            for key in ('path','range','expected','syntax_class','symbol','kinds'):assert a[key]==b[key]
            gain=b['true_positive']-a['true_positive'];report['recovered']+=max(0,gain);report['lost']+=max(0,-gain)
            report['false_local_targets']+=b['false_positive']
            if not b['expected']:
                report['negative_sites']+=1;report['negative_with_observation']+=bool(b['observations']);report['negative_without_observation']+=not b['observations']
            if gain or a['false_positive']!=b['false_positive']:changes.append(dict(before=a,after=b))
            if b['false_negative']:remaining.append((name,b['path'],b['range']))
        expected_remaining += [(name,c['path'],c['range']) for c in old['repositories'][name]['misses'] if c['category']=='no_observation']
        report['repositories'][name]=dict(before=before['metrics'],after=after['metrics'],changes=changes,
            compiler='applied' if 'compiler' in scored else 'AST_fallback_check_cfg',oracle_sha256=digest(root/(name+'-oracle.json')))
    canonical=lambda values:sorted((a,b,tuple(c)) for a,b,c in values)
    report['remaining_exactly_original_no_observation_sites']=canonical(remaining)==canonical(expected_remaining)
    report['remaining']=remaining
    assert report['remaining_exactly_original_no_observation_sites'],'new unexplained misses'
    assert report['lost']==0 and report['false_local_targets']==0,'regression or false local target'
    return report


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('root','golden','binary','output'):p.add_argument(name,type=Path)
    args=p.parse_args();report=audit(args.root.resolve(),args.golden.resolve(),args.binary.resolve())
    with args.output.open('x') as out:json.dump(report,out,indent=2);out.write('\n')
    print(json.dumps({key:value for key,value in report.items() if key not in ('repositories','remaining')}))


if __name__=='__main__':main()
