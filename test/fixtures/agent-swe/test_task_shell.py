"""Run the shipped WSL supervisor, including its filesystem transfer boundary."""
import base64
import json
from pathlib import Path
import subprocess
import unittest

WORKER = (Path(__file__).resolve().parents[3] / "src-tauri/src/modules/ai/task_shell/worker.py").read_text()

def start(command, **changes):
    request = dict(command=command, project=False, capture=True, verify=False, files={}, timeoutMs=3000)
    request.update(changes)
    child = subprocess.Popen(["/usr/bin/python3", "-I", "-c", "import sys;exec(sys.argv[1])", WORKER],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    child.stdin.write(json.dumps(request).encode() + b"\n")
    child.stdin.flush()
    return child

def run(*args, **kwargs):
    with start(*args, **kwargs) as child:
        result = json.loads(child.stdout.readline())
        child.wait(10)
        return result

class TaskShell(unittest.TestCase):
    def test_bytes_modes_and_directories_survive_calls(self):
        files = {"/project/photo.png": base64.b64encode(b"\x89PNG\x00\xff").decode()}
        first = run("mkdir -p /work/empty && cp photo.png /work/out.png && printf '#!/bin/sh\necho ok\n' >/work/go && chmod +x /work/go", project=True, files=files)
        self.assertEqual(first["files"]["/work/out.png"], files["/project/photo.png"])
        second = run("test -d /work/empty && /work/go", files=first["files"], layout=first["layout"], project=True)
        self.assertEqual(second["stdout"], "ok\n")

    def test_scoped_mounts(self):
        self.assertEqual(run("test ! -e /mnt/c && test ! -e /etc/passwd && test ! -e /init && ! touch /project/forbidden")["exitCode"],0)

    def test_verification_is_immutable(self):
        result = run("printf bad > /project/a", files={"/project/a":"YQ=="}, project=True, verify=True)
        self.assertNotEqual(result["exitCode"],0)
        self.assertEqual(result["files"],{})

    def test_failed_exit_never_publishes(self):
        self.assertEqual(run("echo x > partial; exit 2")["files"],{})

    def test_links_are_not_exported(self):
        for command in ["ln -s /usr/bin/bash link", "touch a && ln a b"]:
            self.assertEqual(run(command)["error"],"ai.task_shell_artifact_invalid")

    def test_no_network(self):
        self.assertNotEqual(run("python3 -c 'import socket; socket.socket()'")["exitCode"],0)

    def test_timeout(self):
        self.assertEqual(run("sleep 30 & wait", timeoutMs=80)["error"],"ai.task_shell_timeout")

    def test_awk_process_substitution(self):
        self.assertEqual(run("awk '{print $1}' <(echo hello)")["stdout"],"hello\n")

    def test_log_limit(self):
        self.assertEqual(run("yes x")["error"],"ai.task_shell_output_limit")

    def test_disk_quota(self):
        self.assertNotEqual(run("head -c 5000000 /dev/urandom > full")["exitCode"],0)

    def test_disconnected_owner(self):
        with start("sleep 30", timeoutMs=5000) as child:
            child.stdin.close()
            self.assertEqual(json.loads(child.stdout.readline())["error"],"ai.cancelled")

if __name__ == "__main__":
    unittest.main()
