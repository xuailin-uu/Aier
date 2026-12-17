from pathlib import Path
import runpy
from unittest import TestCase, mock

worker = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'src-tauri/src/modules/ai/task_shell/worker.py'))

class WorkerChecks(TestCase):
    def test_missing_tool_and_capacity_then_reprobe(self):
        check = worker['preflight']
        request = {'files': {'a': 'YQ=='}}
        with mock.patch('os.access', return_value=False):
            self.assertEqual(check(request)[0], 'ai.task_runtime_unavailable')
        with mock.patch('os.access', return_value=True), mock.patch('os.statvfs') as quota:
            quota.return_value.f_frsize = 1
            quota.return_value.f_bavail = 0
            self.assertEqual(check(request)[0], 'ai.task_disk_full')
            quota.return_value.f_bavail = 1
            self.assertIsNone(check(request))

    def test_frames_preserve_bytes_and_skip_partial_skill_files(self):
        import json, base64
        logs, overflow = {"stderr": bytearray()}, set()
        chunks = [b"x" * 8192] * 16 + [b"\xe6", b"\xb5\x8b"]
        with mock.patch("builtins.print") as out:
            for chunk in chunks:
                worker["emit_log"]("stderr", chunk, True, logs, overflow)
            restored = b"".join(base64.b64decode(json.loads(c.args[0])["data"]) for c in out.call_args_list)
        self.assertEqual(restored, b"".join(chunks))
        self.assertEqual(overflow, {"stderr"})
        self.assertEqual(logs["stderr"], b"")
