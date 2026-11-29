#!/usr/bin/env python3
"""Independent rustc THIR spot checks for fixed itoa call sites; not a general oracle."""
import argparse
import hashlib
import json
from pathlib import Path
import re


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('thir',type=Path);p.add_argument('source',type=Path);p.add_argument('output',type=Path)
    args=p.parse_args();text=args.thir.read_text();source=args.source.read_text();records=[]
    for line,local,fragment in [(108,True,'::private::Sealed::write'),(399,False,'::mem::maybe_uninit::'),
                                (426,False,'::mem::maybe_uninit::'),(463,True,'::u128_ext::mulhi')]:
        needle=f'fn_span: src/lib.rs:{line}:';position=text.find(needle);assert position>=0,needle
        block=text[text.rfind('Call {',0,position):position+len(needle)]
        match=re.search(r'ty: FnDef\(DefId\((\d+):(\d+) ~ ([^)]+)\)',block);assert match,block
        crate=int(match[1]);target=match[3];assert (crate==0)==local and fragment in target,target
        token='mulhi' if line==463 else 'write';assert token in source.splitlines()[line-1]
        records.append(dict(path='src/lib.rs',line_one_based=line,local=local,rustc_def_id=f'{crate}:{match[2]}',target=target,
                            source_line=source.splitlines()[line-1].strip()))
    with args.output.open('x') as output:
        json.dump(dict(status='passed',cases=records,thir_sha256=hashlib.sha256(args.thir.read_bytes()).hexdigest(),
                       source_sha256=hashlib.sha256(args.source.read_bytes()).hexdigest(),
                       scope='Four independent rustc source-level static dispatch spot checks; not all SCIP labels or runtime dispatch.'),output,indent=2)
        output.write('\n')
    print('passed',len(records))


if __name__=='__main__':main()
