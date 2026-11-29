#!/usr/bin/env python3
"""Summarize frozen corpus/site and closed-caller peer correspondence separately."""
import argparse
import hashlib
import json
from pathlib import Path
from real_rust_common_graph import normalize, score


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('root',type=Path);p.add_argument('output',type=Path)
    p.add_argument('--quality-prefix',default='quality')
    args=p.parse_args();root=args.root.resolve();report=dict(repositories={},common_aggregate={},limitations=[
        'Frozen rust-analyzer SCIP reference; compiler backend uses same provider family, so this is correspondence rather than independent compiler truth.',
        'Common metric is unique callable pairs in fully labelled macro-free callers, not occurrence precision or whole-repository recall.',
        'Unmappable product anchors/non-callable targets are separately excluded; precision is conditional on mapped callable rows.',
        'No embedding quality, runtime dispatch, compiled execution or whole-program semantics claim.'])
    for name in ('itoa','ryu','memchr'):
        source=root/'sources'/name;cohort=json.loads((root/f'{name}-common-cohort.json').read_text());results={}
        for tool in ('cbm','gitnexus','ragraf'):
            path=root/f'{tool}-{name}-graph.json' if tool!='ragraf' else root/f'ragraf-{name}/graph.json'
            graph=json.loads(path.read_text());pairs,unmapped=normalize(tool,graph,cohort['functions'],source)
            result=score(cohort['admitted'],pairs);result['unmappable_rows_total']=len(unmapped);result['unmappable_rows']=unmapped
            results[tool]=result
        quality=root/(args.quality_prefix+'-'+name)
        native_scores={}
        for mode in ('ast','compiler'):
            path=quality/(mode+'-native.json')
            if not path.exists():continue
            graph=json.loads(path.read_text());pairs,unmapped=normalize('rag',graph,cohort['functions'],source)
            result=score(cohort['admitted'],pairs);result['unmappable_rows_total']=len(unmapped);result['unmappable_rows']=unmapped
            results['rag-'+mode]=result
            native_scores[mode]=json.loads((quality/(mode+'-report.json')).read_text())
        if name=='ryu' and 'rag-ast' in results and 'rag-compiler' not in results:
            results['rag-compiler-fallback']=dict(results['rag-ast'],backend_status='capture_rejected_build_script_cfg_check_cfg')
        report['repositories'][name]=dict(common_results=results,full_site_results=native_scores,
            common_callers=len(cohort['admitted']),common_labelled_calls=sum(f['labelled_calls'] for f in cohort['admitted']),
            exclusions=cohort['excluded'],oracle_sha256=hashlib.sha256((root/f'{name}-oracle.json').read_bytes()).hexdigest())
    for tool in ('cbm','gitnexus','ragraf','rag-ast','rag-compiler-with-fallback'):
        values=[]
        for name,repo in report['repositories'].items():
            key=('rag-compiler' if 'rag-compiler' in repo['common_results'] else 'rag-compiler-fallback') if tool=='rag-compiler-with-fallback' else tool
            if key in repo['common_results']:values.append(repo['common_results'][key])
        if len(values)!=3:continue
        totals={key:sum(v[key] for v in values) for key in ('callers','labelled_calls','true_positive','false_positive','false_negative','exact_callers','unmappable_rows_total')}
        tp,fp,fn=(totals[k] for k in ('true_positive','false_positive','false_negative'))
        totals.update(precision=tp/(tp+fp) if tp+fp else None,recall=tp/(tp+fn) if tp+fn else None)
        report['common_aggregate'][tool]=totals
    with args.output.open('x') as output:json.dump(report,output,indent=2);output.write('\n')
    print(json.dumps(report['common_aggregate'],indent=2))


if __name__=='__main__':main()
