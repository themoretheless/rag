import json
from pathlib import Path
import tempfile
import unittest
try:
    from audit_rust_thir_cohort import audit
except ModuleNotFoundError as error:
    if error.name != "tree_sitter_language_pack":
        raise
    audit = None


@unittest.skipIf(audit is None, "optional Rust qualification requires tree-sitter-language-pack; run pinned qualification venv")
class ThirCorrespondenceTests(unittest.TestCase):
    def test_exact_body_mapping_unicode_and_unmatched_hygiene(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            # UTF8 name occupies two bytes; THIR columns count Unicode scalars.
            source = 'fn é() { b(); }\nfn b() {}\n'
            (root / 'lib.rs').write_text(source)
            cohort = root / 'cohort.json'
            cohort.write_text(json.dumps({'functions': [
                {'path': 'lib.rs', 'anchor': [0, 3]}, {'path': 'lib.rs', 'anchor': [1, 3]}],
                'admitted': [{'path': 'lib.rs', 'anchor': [0, 3], 'calls': [[0, 10]],
                              'expected': [['lib.rs', 1, 3]]}]}))
            dump = root / 'thir.txt'
            text = '''DefId(0:1 ~ demo::é):
body:
        span: lib.rs:1:8: 1:16 (#0)
        Call {
            ty: FnDef(DefId(0:2 ~ demo::b), [])
            fn_span: lib.rs:1:10: 1:13 (#0)
        }
DefId(0:2 ~ demo::b):
body:
        span: lib.rs:2:8: 2:10 (#0)
'''
            dump.write_text(text)
            result = audit(root, cohort, dump)
            self.assertEqual(result['independently_confirmed_pairs'], 1)
            self.assertEqual(result['stage_disagreements'], [])
            dump.write_text(text.replace('1:13 (#0)', '1:13 (#1)'))
            result = audit(root, cohort, dump)
            self.assertEqual(result['independently_confirmed_pairs'], 0)
            self.assertEqual(len(result['retained_unconfirmed_pairs']), 1)
            self.assertFalse(result['absence_proven'])
            # Different target sharing the exact span must not select by oracle expectation.
            duplicate = '''        Call {
            ty: FnDef(DefId(0:9 ~ demo::other), [])
            fn_span: lib.rs:1:10: 1:13 (#0)
        }
'''
            dump.write_text(text.replace('DefId(0:2 ~ demo::b):', duplicate + 'DefId(0:2 ~ demo::b):'))
            result = audit(root, cohort, dump)
            self.assertEqual(result['call_statuses'], {'ambiguous_source_span': 1})
            self.assertEqual(result['independently_confirmed_pairs'], 0)


if __name__ == '__main__':
    unittest.main()
