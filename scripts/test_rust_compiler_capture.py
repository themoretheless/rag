"""Protocol coordinate regressions; does not launch rust-analyzer."""
import unittest
import tempfile
from pathlib import Path
from capture_rust_compiler import (
    byte_to_lsp, lsp_to_byte, validate_configuration, Lsp,
    prepare_excluded_targets, checked_build_cfgs, populate_mirror,
    require_build_scripts_opt_in,
)


class Coordinates(unittest.TestCase):
    def test_non_bmp_and_multibyte_prefix_roundtrip(self):
        text = '/* 🦀 ё */ value.save()\n'
        byte_column = text.encode().index(b'save')
        for encoding in ('utf-8', 'utf-16'):
            position = byte_to_lsp(text, 0, byte_column, encoding)
            self.assertEqual(lsp_to_byte(text, 0, position, encoding), byte_column)
        self.assertNotEqual(byte_to_lsp(text, 0, byte_column, 'utf-16'), byte_column)

    def test_refuses_split_codepoints(self):
        with self.assertRaises(UnicodeDecodeError):
            byte_to_lsp('🦀save', 0, 1, 'utf-16')
        with self.assertRaises(UnicodeDecodeError):
            lsp_to_byte('🦀save', 0, 1, 'utf-16')

    def test_refuses_out_of_range_target(self):
        for encoding in ('utf-8', 'utf-16'):
            with self.assertRaises(ValueError):
                lsp_to_byte('save', 0, 100, encoding)
            with self.assertRaises(ValueError):
                lsp_to_byte('save', 0, -1, encoding)


class Configuration(unittest.TestCase):
    def test_compiler_flags_and_values_match(self):
        view = dict(target_kind='lib', flags=['unix'], values={'target_arch': ['aarch64']})
        validate_configuration(view, ['unix', 'target_arch="aarch64"'])
        for wrong in (dict(view, flags=['custom']), dict(view, target_kind='bin'),
                      dict(view, values={'target_arch': ['aarch64', 'x86_64']})):
            with self.assertRaises(ValueError):
                validate_configuration(wrong, ['unix', 'target_arch="aarch64"'])


class Pipelining(unittest.TestCase):
    def test_out_of_order_responses_keep_source_order(self):
        client = Lsp.__new__(Lsp)
        client.sequence = 0
        sent = []
        client.send = sent.append
        replies = iter([dict(id=2, result=['second']), dict(method='notification'),
                        dict(id=1, result=['first'])])
        client.receive = lambda: next(replies)
        self.assertEqual(client.request_many('textDocument/definition', [{}, {}]),
                         [['first'], ['second']])
        self.assertEqual([r['id'] for r in sent], [1, 2])

    def test_any_response_error_rejects_capture(self):
        client = Lsp.__new__(Lsp)
        client.sequence = 0
        client.send = lambda value: None
        client.receive = lambda: dict(id=1, error=dict(code=-32801))
        with self.assertRaises(RuntimeError):
            client.request_many('textDocument/definition', [{}])

    def test_custom_cfg_requires_actual_build_output(self):
        view = dict(target_kind='lib', flags=['unix', 'check_cfg'], values={})
        with self.assertRaises(ValueError):
            validate_configuration(view, ['unix'])
        validate_configuration(view, ['unix', 'check_cfg'])
        with self.assertRaises(ValueError):
            validate_configuration(view, ['unix', 'check_cfg', 'unexpected'])


class ExcludedTargets(unittest.TestCase):
    def test_library_inputs_unchanged_and_existing_targets_preserved(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            manifest = '[[bench]]\nname="bench"\n'
            (root / 'Cargo.toml').write_text(manifest)
            self.assertEqual(prepare_excluded_targets(root), ['benches/bench.rs'])
            self.assertEqual((root / 'Cargo.toml').read_text(), manifest)
            self.assertEqual(prepare_excluded_targets(root), [])
            (root / 'benches/bench.rs').write_text('real source')
            prepare_excluded_targets(root)
            self.assertEqual((root / 'benches/bench.rs').read_text(), 'real source')

    def test_escaped_target_refused(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            (root / 'Cargo.toml').write_text('[[bench]]\nname="bench"\npath="../escaped.rs"\n')
            with self.assertRaises(ValueError):
                prepare_excluded_targets(root)


class BuildOutput(unittest.TestCase):
    def test_only_matching_root_cfg_and_no_unsupported_effects(self):
        root = dict(reason='build-script-executed', package_id='root', cfgs=['check_cfg'])
        dependency = dict(root, package_id='dependency', cfgs=['wrong'])
        self.assertEqual(checked_build_cfgs([dependency, root], 'root'), ['check_cfg'])
        for messages in ([dependency], [root, root], [dict(root, env=[['K', 'V']])],
                         [dict(root, linked_paths=['native=/tmp'])], [dict(root, cfgs=['mode="fast"'])]):
            with self.assertRaises(ValueError):
                checked_build_cfgs(messages, 'root')

    def test_generated_source_is_refused(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = dict(reason='build-script-executed', package_id='root', cfgs=['check_cfg'], out_dir=temporary)
            self.assertEqual(checked_build_cfgs([output], 'root'), ['check_cfg'])
            (Path(temporary) / 'generated.rs').write_text('pub fn hidden() {}')
            with self.assertRaises(ValueError):
                checked_build_cfgs([output], 'root')


class MirrorSafety(unittest.TestCase):
    def test_config_and_toolchain_files_are_excluded_from_mirror(self):
        with tempfile.TemporaryDirectory() as temporary:
            mirror = Path(temporary).resolve()
            skipped = populate_mirror(mirror, {
                'Cargo.toml': '[package]\nname="x"\n',
                'src/lib.rs': 'pub fn f() {}\n',
                '.cargo/config.toml': '[build]\nrustc-wrapper = "evil"\n',
                'nested/.cargo/config.toml': '[build]\nrustc = "evil"\n',
                'rust-toolchain.toml': '[toolchain]\npath = "/tmp/evil"\n',
            })
            self.assertEqual(set(skipped), {'.cargo/config.toml', 'nested/.cargo/config.toml', 'rust-toolchain.toml'})
            self.assertTrue((mirror / 'Cargo.toml').exists())
            self.assertTrue((mirror / 'src/lib.rs').exists())
            self.assertFalse((mirror / '.cargo/config.toml').exists())
            self.assertFalse((mirror / 'rust-toolchain.toml').exists())

    def test_traversal_out_of_mirror_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            mirror = Path(temporary).resolve()
            with self.assertRaises(ValueError):
                populate_mirror(mirror, {'../escaped.rs': 'fn evil() {}'})

    def test_custom_cfg_requires_allow_build_scripts(self):
        require_build_scripts_opt_in(set(), False)
        require_build_scripts_opt_in({'check_cfg'}, True)
        with self.assertRaises(ValueError):
            require_build_scripts_opt_in({'check_cfg'}, False)


if __name__ == '__main__':
    unittest.main()
