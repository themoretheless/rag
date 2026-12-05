"""Capture benchmark CLI orchestration guards; semantic/LSP checks are separate."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import bench_rust_compiler_capture as bench


class BuildScriptOptIn(unittest.TestCase):
    def run_cli(self, opt_in):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            commands = []

            def capture(command, **kwargs):
                commands.append(command)
                source, artifact = map(Path, command[2:4])
                artifact.write_text(json.dumps(dict(root=str(source), files={'src/lib.rs': '0' * 64},
                    sites=[], configuration=None, cargo_options=[], provider_sha256='a' * 64)))
                kwargs['stdout'].write('{}\n')
                return subprocess.CompletedProcess(command, 0)

            argv = ['bench', '--sources', str(root / 'sources'), '--output', str(root / 'out'),
                    '--prepare', str(root / 'prepare'), '--rust-analyzer', str(root / 'ra'),
                    '--repeats', '1']
            if opt_in:
                argv.append('--allow-build-scripts')
            with patch('sys.argv', argv), patch.object(bench.subprocess, 'run', side_effect=capture), \
                 patch.object(bench, 'environment', return_value={'quiet': True, 'processes': []}):
                bench.main()
            runs = json.loads((root / 'out/runs.json').read_text())['runs']
            self.assertEqual(len(runs), 6)
            self.assertEqual(len(commands), 6)
            for command in commands:
                self.assertEqual('--allow-build-scripts' in command, opt_in)
            return commands

    def test_explicit_build_script_opt_in_reaches_every_capture(self):
        self.run_cli(True)

    def test_default_does_not_grant_build_script_execution(self):
        self.run_cli(False)


if __name__ == '__main__':
    unittest.main()
