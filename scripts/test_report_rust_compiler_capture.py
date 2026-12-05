"""Reject forged final-control receipts using actual capture and graph evidence."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import report_rust_compiler_capture as report
from qualify_rust_corpus import evaluate


def write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + '\n')


class FinalControlAudit(unittest.TestCase):
    def fixture(self, root):
        run, baseline = root / 'run', root / 'baseline'
        source = (baseline / 'sources/ryu').resolve()
        source.mkdir(parents=True)
        path = source / 'src/lib.rs'
        path.parent.mkdir()
        text = 'pub fn target() {}\npub fn run() { target(); }\n'
        path.write_text(text)
        column = text.split('\n')[1].index('target();')
        case = dict(path='src/lib.rs', range=[1, column, 1, column + 6], syntax_class='direct_call',
                    expected=[dict(path='src/lib.rs', range=[0, 7, 0, 13])])
        oracle = dict(cases=[case])
        write(baseline / 'ryu-oracle.json', oracle)
        control = run / 'determinism'
        control.mkdir(parents=True)
        native = dict(symbols=[dict(id='target', path=str(path), start_byte=0, end_byte=text.index('\n'), name='target')],
                      bound_references=[dict(reference=dict(path=str(path), line=2, column=column + 1, expression='target', is_call=True),
                                             candidates=['target'], resolution_basis='compiler_snapshot', resolution='resolved_static')])
        scored = evaluate(native, oracle, source)
        scored.pop('symbols')
        artifact = dict(root=str(source), files={'src/lib.rs': '0' * 64}, sites=[dict(path='src/lib.rs', line=1, column=column,
                        definitions=[dict(path='src/lib.rs', line=0, column=7)], state='resolved')],
                        configuration=None, cargo_options=[], provider_sha256='a' * 64)
        write(run / 'ryu-0-w16.rust-semantics.json', artifact)
        runs = []
        for index in range(2):
            capture = control / f'ryu-{index}.rust-semantics.json'
            write(capture, artifact)
            runs.append(dict(command=['python3', 'capture.py', str(source), str(capture)],
                             artifact_sha256=hashlib.sha256(capture.read_bytes()).hexdigest()))
        write(control / 'checks.json', dict(identical_artifact_bytes=True, definition_parity_with_timed_cohort=True, runs=runs))
        reports = []
        quality = control / 'quality-ryu'
        inputs = {'src/lib.rs': hashlib.sha256(path.read_bytes()).hexdigest()}
        for mode in ('ast', 'compiler'):
            item = dict(mode=mode, metrics=scored['metrics'], metrics_by_syntax=scored['metrics_by_syntax'], parity_sites=1,
                        native_mcp_parity=True, status=dict(versions=dict(index_format=94),capabilities=dict(rust_compiler=dict(artifacts=[dict(status='applied', accepted_sites=1)]))))
            reports.append(item)
            write(quality / f'{mode}-native.json', native)
            write(quality / f'{mode}-scored.json', scored)
            write(quality / f'{mode}-report.json', item)
            write(quality / f'{mode}-parity.json', [dict(path='src/lib.rs', line=1, column=column, candidates=['target'])])
        summary = dict(runs=reports, inputs=inputs, source=str(source), binary_sha256='b' * 64, native_sha256='c' * 64)
        write(quality / 'summary.json', summary)
        write(run / 'quality-ryu/summary.json', summary)
        write(run / 'quality-ryu/compiler-scored.json', scored)
        write(run / 'runs.json', dict(runs=[{}] * 18))
        write(run / 'rag-timing-runs/runs.json', dict(runs=[{}] * 36))
        write(run / 'peer-timing-runs/runs.json', dict(runs=[{}] * 54))
        return run, baseline, control

    def test_report_rejects_changed_actual_artifact_before_publication(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            run, baseline, control = self.fixture(root)
            with (control / 'ryu-1.rust-semantics.json').open('a') as output:
                output.write(' ')
            destination = root / 'output'
            original_mkdir = Path.mkdir

            def mkdir(path, *args, **kwargs):
                if path == destination:
                    raise RuntimeError('publication reached despite forged control receipt')
                return original_mkdir(path, *args, **kwargs)

            with patch('sys.argv', ['report', '--run', str(run), '--baseline', str(baseline), '--output', str(destination)]), \
                 patch.object(Path, 'mkdir', new=mkdir):
                with self.assertRaisesRegex(ValueError, 'artifact bytes'):
                    report.main()
            self.assertFalse(destination.exists())

    def test_valid_controls_recomputed_from_native_and_parity(self):
        with tempfile.TemporaryDirectory() as temporary:
            run, baseline, _ = self.fixture(Path(temporary).resolve())
            result = report.audit_final_controls(run, baseline)
            self.assertEqual(result['metrics']['compiler']['true_positive'], 1)
            self.assertTrue(result['identical_artifact_bytes'])

    def test_legacy_summary_without_raw_mcp_rows_is_not_auditable(self):
        with tempfile.TemporaryDirectory() as temporary:
            run, baseline, control = self.fixture(Path(temporary).resolve())
            (control / 'quality-ryu/compiler-parity.json').unlink()
            with self.assertRaisesRegex(ValueError, 'MCP parity evidence missing'):
                report.audit_final_controls(run, baseline)

    def test_forged_hash_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            run, baseline, control = self.fixture(Path(temporary).resolve())
            record = json.loads((control / 'checks.json').read_text())
            record['runs'][0]['artifact_sha256'] = 'f' * 64
            write(control / 'checks.json', record)
            with self.assertRaisesRegex(ValueError, 'artifact hash'):
                report.audit_final_controls(run, baseline)

    def test_forged_native_score_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            run, baseline, control = self.fixture(Path(temporary).resolve())
            path = control / 'quality-ryu/compiler-native.json'
            native = json.loads(path.read_text())
            native['bound_references'][0]['candidates'] = []
            write(path, native)
            with self.assertRaisesRegex(ValueError, 'native score'):
                report.audit_final_controls(run, baseline)

    def test_forged_mcp_parity_flag_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            run, baseline, control = self.fixture(Path(temporary).resolve())
            path = control / 'quality-ryu/compiler-parity.json'
            parity = json.loads(path.read_text())
            parity[0]['candidates'] = []
            write(path, parity)
            with self.assertRaisesRegex(ValueError, 'MCP parity'):
                report.audit_final_controls(run, baseline)


class ReportContext(unittest.TestCase):
    def test_actual_format_host_and_generation_time_are_used(self):
        value = report.checked_report_context(dict(cpu='Actual CPU', macos='99.1'), [94, 94],
                                              generated_at='2026-12-05T00:00:00+00:00')
        self.assertEqual(value['index_format'], 94)
        self.assertEqual(value['host_label'], 'Actual CPU / macOS 99.1')
        self.assertEqual(value['generated_at_utc'], '2026-12-05T00:00:00+00:00')
        self.assertNotIn('92', json.dumps(value))
        self.assertNotIn('M4', json.dumps(value))
        self.assertNotIn('2026-11-29', json.dumps(value))

    def test_forged_or_missing_format_evidence_is_rejected(self):
        for versions in ([92, 94], [94, None], ['94'], [], [True], [0]):
            with self.subTest(versions=versions), self.assertRaisesRegex(ValueError, 'index format'):
                report.checked_report_context({}, versions)

    def test_absent_host_metadata_is_not_replaced_with_historical_machine(self):
        value = report.checked_report_context({}, [94])
        self.assertEqual(value['host_label'], 'CPU unrecorded / OS unrecorded')


if __name__ == '__main__':
    unittest.main()
