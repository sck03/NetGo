import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'scripts'))
from native_cache import record, reusable
from build_diagnostics import gradle


class NativeCacheTests(unittest.TestCase):
    def test_cache_rejects_changed_inputs_and_missing_or_corrupt_output(self):
        with tempfile.TemporaryDirectory() as folder:
            prefix = Path(folder)
            outputs = ('libssl.a', 'libcrypto.a')
            for name in outputs:
                (prefix / name).write_bytes(b'archive')
            inputs = {'commit': 'abc', 'sdk': '1', 'flags': ['no-shared']}
            self.assertFalse(reusable(prefix, inputs, outputs))
            record(prefix, inputs, outputs)
            self.assertTrue(reusable(prefix, inputs, outputs))
            self.assertFalse(reusable(prefix, dict(inputs, sdk='2'), outputs))
            (prefix / outputs[1]).write_bytes(b'partial')
            self.assertFalse(reusable(prefix, inputs, outputs))
            (prefix / outputs[1]).unlink()
            self.assertFalse(reusable(prefix, inputs, outputs))
            with self.assertRaises(ValueError):
                record(prefix, inputs, outputs)

    def test_gradle_logs_failure_without_retrying_invalid_configuration(self):
        import subprocess
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / 'build.log'
            with mock.patch('build_diagnostics.time.sleep') as sleep:
                with self.assertRaises(subprocess.CalledProcessError):
                    gradle([sys.executable, '-c', 'print("Plugin was not found");raise SystemExit(1)'],
                           cwd=folder, env=None, log=log)
                sleep.assert_not_called()
            self.assertIn('Plugin was not found', log.read_text())

    def test_gradle_rate_limit_before_long_trace_does_not_mask_next_failure(self):
        import subprocess
        command = '''
from pathlib import Path
if not Path('retried').exists():
    Path('retried').touch()
    print('Failed to get resource: GET. [HTTP 429: https://repo.example/plugin.pom)]')
    print('Plugin Repositories (could not resolve plugin artifact)')
    print('    at gradle.frame()\\n' * 300)
else:
    print('Could not resolve plugin artifact: 404')
raise SystemExit(1)
'''
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / 'build.log'
            with mock.patch('build_diagnostics.time.sleep') as sleep, mock.patch('builtins.print'):
                with self.assertRaises(subprocess.CalledProcessError):
                    gradle([sys.executable, '-c', command], cwd=folder, env=None, log=log)
                sleep.assert_called_once_with(15)
            self.assertEqual(log.read_text().count('Attempt '), 2)

    def test_transient_download_retries_are_bounded(self):
        import subprocess
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / 'build.log'
            with mock.patch('build_diagnostics.time.sleep') as sleep:
                with self.assertRaises(subprocess.CalledProcessError):
                    gradle([sys.executable, '-c', 'print("Could not GET: status code 503");raise SystemExit(1)'],
                           cwd=folder, env=None, log=log)
                self.assertEqual(sleep.call_count, 2)
            self.assertEqual(log.read_text().count('Attempt '), 3)


if __name__ == '__main__':
    unittest.main()
