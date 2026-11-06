"""Real signals are restricted to processes created by these tests."""
import importlib.util
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('stop_codex', Path(__file__).parents[1] / 'scripts/stop-codex.py')
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)


class StopCodexTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.processes = []

    def tearDown(self):
        for process in self.processes:
            if process.poll() is None:
                process.kill()
            process.wait()
        self.temp.cleanup()

    def spawn(self, allowed=True, ignore_term=False):
        directory = self.root / ('.codex' if allowed else 'unrelated')
        directory.mkdir(exist_ok=True)
        exe = directory / 'codex'
        if not exe.exists():
            shutil.copy('/bin/sleep', exe)
        process = subprocess.Popen([str(exe), '60'], preexec_fn=(
            lambda: signal.signal(signal.SIGTERM, signal.SIG_IGN)) if ignore_term else None)
        self.processes.append(process)
        return process

    def stop_fixture(self, targets, grace=.15):
        # The final global inspection is read-only; isolate it for deterministic counts.
        with patch.object(helper, 'inspect', return_value=[]):
            return helper.stop(targets, grace)

    def test_executable_allowlist(self):
        self.assertTrue(helper.allowed_executable('/root/.codex/bin/codex'))
        self.assertTrue(helper.allowed_executable('/root/.vscode-server/extensions/openai.chatgpt-1/bin/codex'))
        self.assertFalse(helper.allowed_executable('/tmp/codex'))
        self.assertFalse(helper.allowed_executable('/root/.codex/bin/bash'))
        self.assertFalse(helper.allowed_executable('/root/.codex/bin/codex-helper'))

    def test_graceful_exit_and_unrelated_survives(self):
        target = self.spawn()
        unrelated = self.spawn(False)
        result = self.stop_fixture([helper.identity(target.pid)])
        self.assertEqual(result['errors'], [])
        self.assertEqual(result['forced'], 0)
        self.assertIsNotNone(target.poll())
        self.assertIsNone(unrelated.poll())

    def test_stubborn_process_is_killed_and_reaped(self):
        target = self.spawn(ignore_term=True)
        result = self.stop_fixture([helper.identity(target.pid)])
        self.assertEqual(result['forced'], 1)
        self.assertEqual(result['errors'], [])
        self.assertEqual(target.wait(), -signal.SIGKILL)

    def test_identity_mismatch_is_never_signalled(self):
        target = self.spawn()
        item = helper.identity(target.pid)
        item['start'] = '0'
        result = self.stop_fixture([item])
        self.assertEqual(len(result['errors']), 1)
        self.assertIsNone(target.poll())

    def test_unallowlisted_executable_is_never_signalled(self):
        target = self.spawn(False)
        result = self.stop_fixture([helper.identity(target.pid)])
        self.assertEqual(len(result['errors']), 1)
        self.assertIsNone(target.poll())

    def test_already_exited_is_idempotent(self):
        target = self.spawn()
        item = helper.identity(target.pid)
        target.terminate()
        target.wait()
        result = self.stop_fixture([item])
        self.assertEqual(result['errors'], [])

    def test_permission_error_is_reported(self):
        target = self.spawn()
        with patch.object(os, 'pidfd_open', side_effect=PermissionError('denied')):
            result = self.stop_fixture([helper.identity(target.pid)])
        self.assertEqual(len(result['errors']), 1)
        self.assertIsNone(target.poll())

    def test_inspect_finds_only_executables(self):
        target = self.spawn()
        unrelated = self.spawn(False)
        found = {item['pid'] for item in helper.inspect()}
        self.assertIn(target.pid, found)
        self.assertNotIn(unrelated.pid, found)

    def test_cli_stop_protocol_never_expands_snapshot(self):
        target = self.spawn()
        unrelated = self.spawn(False)
        import json
        result = subprocess.run([sys.executable, str(Path(helper.__file__)), '--stop'],
                                input=json.dumps([helper.identity(target.pid)]), text=True,
                                capture_output=True, check=True, timeout=15)
        result = json.loads(result.stdout)
        self.assertEqual(result['errors'], [])
        self.assertNotIn(target.pid, {item['pid'] for item in result['remaining']})
        self.assertIsNotNone(target.poll())
        self.assertIsNone(unrelated.poll())


if __name__ == '__main__':
    unittest.main()
