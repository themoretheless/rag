import json
from pathlib import Path
import tempfile
import unittest
try:
    from real_rust_common_graph import inventory, closed_callers, normalize, score
    IMPORT_ERROR = None
except ModuleNotFoundError as exc:
    IMPORT_ERROR = exc


@unittest.skipIf(IMPORT_ERROR is not None, f'optional dependency missing: {IMPORT_ERROR}')
class Comparison(unittest.TestCase):
    def fixture(self, text='fn leaf(){}\nfn wrong(){}\nfn run(){ leaf(); }\n'):
        temporary=tempfile.TemporaryDirectory();self.addCleanup(temporary.cleanup)
        root=Path(temporary.name);(root/'src').mkdir();(root/'src/lib.rs').write_text(text)
        return root, inventory(root)

    def oracle(self):
        return dict(cases=[dict(path='src/lib.rs',range=[2,10,2,14],syntax_class='direct_call',
                               expected=[dict(path='src/lib.rs',range=[0,3,0,7])])])

    def test_label_and_normalized_coordinates(self):
        root,functions=self.fixture();admitted,excluded=closed_callers(functions,self.oracle())
        self.assertEqual(len(admitted),1);self.assertFalse(excluded)
        for tool,row in [('cbm',['src/lib.rs','3','run','src/lib.rs','1','leaf','{}']),
                         ('gitnexus',['src/lib.rs','2','run','src/lib.rs','0','leaf'])]:
            pairs,unmapped=normalize(tool,dict(rows=[row]),functions,root)
            result=score(admitted,pairs)
            self.assertEqual((result['true_positive'],result['false_positive'],result['false_negative']),(1,0,0))
            self.assertFalse(unmapped)

    def test_wrong_local_definition_is_not_hidden(self):
        root,functions=self.fixture();admitted,_=closed_callers(functions,self.oracle())
        pairs,_=normalize('cbm',dict(rows=[['src/lib.rs','3','run','src/lib.rs','2','wrong','{}']]),functions,root)
        result=score(admitted,pairs)
        self.assertEqual((result['true_positive'],result['false_positive'],result['false_negative']),(0,1,1))

    def test_unlabelled_calls_and_macros_do_not_enter_closed_denominator(self):
        _,functions=self.fixture('fn leaf(){}\nfn wrong(){}\nfn run(){ leaf(); wrong(); }\n')
        admitted,excluded=closed_callers(functions,self.oracle());self.assertEqual(admitted,[]);self.assertEqual(excluded,dict(unlabelled_call=1))
        _,functions=self.fixture('fn leaf(){}\nfn wrong(){}\nfn run(){ leaf(); assert!(true); }\n')
        admitted,excluded=closed_callers(functions,self.oracle());self.assertEqual(admitted,[]);self.assertEqual(excluded,dict(macro_body=1))

    def test_unknown_anchor_is_reported_separately_from_wrong_local_target(self):
        root,functions=self.fixture();admitted,_=closed_callers(functions,self.oracle())
        pairs,unmapped=normalize('gitnexus',dict(rows=[['src/lib.rs','2','run','src/lib.rs','','Synthetic']]),functions,root)
        result=score(admitted,pairs)
        self.assertEqual(len(unmapped),1);self.assertEqual(result['false_positive'],0);self.assertEqual(result['false_negative'],1)


if __name__=='__main__':unittest.main()
