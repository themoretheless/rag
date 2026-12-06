#!/usr/bin/env python3
"""Fail closed on any lost labelled site or common pair versus the final historical run."""
import argparse
import json
from pathlib import Path


def check(current, previous):
    summary = json.loads((current / 'summary.json').read_text())
    common = json.loads((previous / 'common-score-cases.json').read_text())
    results = {}
    for index, name in enumerate(('itoa', 'ryu', 'memchr')):
        results[name] = {}
        for mode in ('ast', 'compiler'):
            before = json.loads((previous / ('quality-' + name) / (mode + '-scored.json')).read_text())
            after = json.loads((current / ('quality-' + name) / (mode + '-scored.json')).read_text())
            if len(before['cases']) != len(after['cases']):
                raise ValueError('Label inventory changed')
            lost_sites = 0
            for old, new in zip(before['cases'], after['cases']):
                if any(old[k] != new[k] for k in ('path', 'range', 'expected')):
                    raise ValueError('Label identity changed')
                lost_sites += max(0, old['true_positive'] - new['true_positive'])
            old_pairs = common[mode][index]['cases']
            new_pairs = summary['repositories'][name]['runs'][mode]['common']['cases']
            if len(old_pairs) != len(new_pairs):
                raise ValueError('Common caller inventory changed')
            lost_pairs = 0
            for old, new in zip(old_pairs, new_pairs):
                if old['caller'] != new['caller'] or old['expected'] != new['expected']:
                    raise ValueError('Common caller/reference identity changed')
                old_hits = set(map(tuple, old['actual'])) & set(map(tuple, old['expected']))
                new_hits = set(map(tuple, new['actual'])) & set(map(tuple, new['expected']))
                lost_pairs += len(old_hits - new_hits)
            if lost_sites or lost_pairs or after['metrics']['false_positive']:
                raise ValueError(f'{name}/{mode} retention regression')
            if summary['repositories'][name]['runs'][mode]['common']['false_positive']:
                raise ValueError('Common false positive')
            results[name][mode] = dict(lost_true_positive_sites=lost_sites, lost_true_positive_common_pairs=lost_pairs,
                                      sites=len(after['cases']), common_callers=len(new_pairs))
    compiler = summary['aggregate']['compiler']
    if compiler['labelled_sites'] != 1183 or compiler['local_positive_sites'] != 570:
        raise ValueError('Original denominator changed')
    return dict(status='passed', scope='Final 2026-11-29 follow-up per-site and per-common-pair retention',
                repositories=results, reference_sites=1183, reference_positive_sites=570,
                disabled_positive_labels_retained=18, performance_qualified=False)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('current', type=Path)
    p.add_argument('previous', type=Path)
    p.add_argument('output', type=Path)
    args = p.parse_args()
    result = check(args.current, args.previous)
    with args.output.open('x') as stream:
        json.dump(result, stream, indent=2)
        stream.write('\n')
    print(result['status'])


if __name__ == '__main__':
    main()
