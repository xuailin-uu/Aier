"""Exercise default pytest cache placement through the production WSL worker."""
import base64
import json
import os
import select
import subprocess
import unittest
from pathlib import Path


class ProjectTestCache(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("TOOLBOX_T08_PYTHON_DEPS"), "requires the isolated T08 Python dependencies")
    def test_plain_pytest_does_not_add_delivery_files(self):
        root = Path(__file__).resolve().parents[4]
        shell = root / "src-tauri/src/modules/ai/task_shell"
        source = b"def test_sum():\n    assert 1 + 2 == 3\n"
        files = {"/project/test_sum.py": base64.b64encode(source).decode("ascii")}
        request = {
            "project": True, "capture": True, "files": files, "network": False,
            "acceptancePython": os.environ["TOOLBOX_T08_PYTHON_DEPS"], "timeoutMs": 10000,
            "command": "python3 -m pytest -q && test -f /tmp/cache/pytest/v/cache/nodeids",
        }
        with subprocess.Popen(
            ["/usr/bin/python3", "-I", "-c", "import sys; exec(sys.argv[1])",
             (shell / "worker.py").read_text(), (shell / "drive_files.py").read_text(), "13"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        ) as child:
            # Keep the input pipe open until the worker replies: EOF cancels a task.
            child.stdin.write(json.dumps(request) + "\n")
            child.stdin.flush()
            if not select.select([child.stdout], [], [], 18)[0]:
                child.kill()
                self.fail("Task worker did not return a cache verification receipt")
            receipt = json.loads(child.stdout.readline())
            child.wait(timeout=15)
        self.assertIsNone(receipt["error"], receipt.get("stderr"))
        self.assertEqual(receipt["exitCode"], 0, receipt.get("stderr"))
        self.assertIn("1 passed", receipt["stdout"])
        self.assertEqual(receipt["files"], files)
