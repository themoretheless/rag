"""The store seam moved crates; the metrics scanner must follow it."""
import tempfile
import unittest
from pathlib import Path

import refactor_metrics as m


class LengthBuckets(unittest.TestCase):
    def test_thresholds_are_exclusive(self):
        self.assertEqual(m.length_buckets([80, 81, 100, 101, 200, 201]), {80: 5, 100: 3, 200: 1})

    def test_rows_parse_back_from_the_printed_width(self):
        # `--long` prints `{length:5d}`; a shell pipeline over those padded rows
        # silently miscounts, so the summary owns the bucket numbers.
        lengths = [2201, 500, 199, 101, 81, 80, 3]
        rows = [int(f"{n:5d}  src/a.rs:1  f{n}".split()[0]) for n in lengths]
        self.assertEqual(m.length_buckets(rows), {80: 5, 100: 4, 200: 2})


class StoreBucket(unittest.TestCase):
    def test_both_db_locations_count_as_db(self):
        self.assertEqual(m.store_bucket("crates/rag-store-duckdb/src/db/store.rs"), "db")
        self.assertEqual(m.store_bucket("src/db/store.rs"), "db")

    def test_other_paths_are_outside(self):
        for rel in (
            "crates/rag-store-duckdb/src/db_repair.rs",
            "src/maintain/apply.rs",
            "crates/rag-mcp-core/src/graph.rs",
        ):
            self.assertEqual(m.store_bucket(rel), "outside")


class IsTestFile(unittest.TestCase):
    def test_test_layouts_detected(self):
        for rel in ("tests/behavior.rs", "src/x/tests.rs", "src/x/testkit.rs", "src/x/foo_tests.rs"):
            self.assertTrue(m.is_test_file(Path(rel)), rel)

    def test_production_files_not_test(self):
        for rel in ("src/watch.rs", "crates/rag-store-duckdb/src/db/store.rs"):
            self.assertFalse(m.is_test_file(Path(rel)), rel)


class Strip(unittest.TestCase):
    SOURCE = 'fn a() { /* nested { b() } */ let s = "x{y"; let r = r#"z}w"#; let c = \'\\n\'; }\n'

    def test_braces_in_comments_and_literals_are_blanked(self):
        out = m.strip(self.SOURCE)
        for token in ("nested", "x{y", "z}w"):
            self.assertNotIn(token, out)

    def test_layout_survives(self):
        out = m.strip(self.SOURCE)
        self.assertEqual(len(out), len(self.SOURCE))
        self.assertEqual([i for i, c in enumerate(out) if c == "\n"], [i for i, c in enumerate(self.SOURCE) if c == "\n"])

    def test_lifetime_is_not_a_char_literal(self):
        out = m.strip("fn f<'a>(x: &'a str) -> usize { x.len() }\n")
        self.assertIn("'a", out)


class Scan(unittest.TestCase):
    def scan(self, body):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "src").mkdir()
            path = root / "src" / "thing.rs"
            path.write_text(body, encoding="utf-8")
            previous, m.ROOT = m.ROOT, root
            try:
                return m.scan(path)
            finally:
                m.ROOT = previous

    def test_functions_inside_cfg_test_are_not_production(self):
        records, lines, file_test = self.scan(
            "pub fn real() -> usize {\n    1 + 2\n}\n"
            "#[cfg(test)]\nmod tests {\n    #[test]\n    fn checks() {\n        assert!(true);\n    }\n}\n"
        )
        self.assertFalse(file_test)
        by_name = {name: rec for rec in records for name in [rec[0]]}
        self.assertEqual(sorted(by_name), ["checks", "real"])
        self.assertFalse(by_name["real"][3])
        self.assertTrue(by_name["checks"][3])

    def test_only_inherent_impl_store_counts(self):
        records, _, _ = self.scan(
            "impl Store {\n    fn a(&self) {}\n}\n"
            "impl Provider for Store {\n    fn b(&self) {}\n}\n"
            "impl Other {\n    fn c(&self) {}\n}\n"
        )
        flags = {rec[0]: rec[4] for rec in records}
        self.assertEqual(flags, {"a": True, "b": False, "c": False})

    def test_trait_declaration_without_body_is_not_counted(self):
        records, _, _ = self.scan("trait T {\n    fn sig(&self);\n    fn body(&self) {}\n}\n")
        self.assertEqual([rec[0] for rec in records], ["body"])


if __name__ == "__main__":
    unittest.main()
