"""G06/G09 run the production recovery ledger across killed processes."""

import json
from http.server import BaseHTTPRequestHandler, HTTPServer
import os
from pathlib import Path
import select
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread
from types import SimpleNamespace
from unittest import TestCase, skipUnless
from unittest.mock import Mock, patch

import develop
from events import Journal
from recovery import Recovery, fingerprint
from run import ResourceScope, Sandbox, TaskFailure, require, run_agent
from test_p0_verdict import sample_archive


IMAGE = {"image": "frozen", "id": "frozen", "preflight": "frozen"}
INPUTS = fingerprint({"image": IMAGE, "model": None, "provider": None, "seconds": 30, "suite": develop.REVISION})
TOOL = {"order": "PR-17", "quantity": 4}


def interrupted_worker(root, boundary):
    image = fixture_image() if boundary == "docker-lost" else IMAGE
    with Recovery.open(root, "A00", task_inputs(image)) as recovery:
        recovery.start_runtime(30)
        step = recovery.admit_model()
        recovery.model_usage(step, 19, 4)
        if boundary != "before-dispatch":
            first = develop.export_candidate(root, "A00", "first", sample_archive())
            recovery.seal(first, develop.sha256(first.read_bytes()).hexdigest(), "done")
            recovery.admit_tool("PR-17", TOOL)
            if boundary == "after-commit":
                with sqlite3.connect(root / "service.sqlite") as target:
                    target.execute("CREATE TABLE orders (id TEXT PRIMARY KEY, quantity INTEGER)")
                    target.execute("INSERT INTO orders VALUES (?, ?)", (TOOL["order"], TOOL["quantity"]))
            elif boundary == "docker-lost":
                owner = "toolbox-fullstack-g06-" + recovery.state["task"]
                recovery.owner(owner)
                sandbox = Sandbox(owner, image["image"])
                sandbox.start(expected_image=image["id"])
                require(*sandbox.shell("printf 'partially completed' > work.txt"), "模拟已发生的工作区副作用")
        print(recovery.state["task"], flush=True)
        sys.stdin.read()


def task_inputs(image):
    return fingerprint({"image": image, "model": None, "provider": None, "seconds": 30, "suite": develop.REVISION})


def fixture_image():
    directory = Path(os.environ["FULLSTACK_P0_EVIDENCE"])
    return json.loads((directory / f"images-{develop.REVISION}.json").read_text())["A00"]


class CrossProcessTests(TestCase):
    def stop_at(self, root, boundary, inputs=INPUTS):
        with subprocess.Popen([sys.executable, "-B", __file__, str(root), boundary],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as child:
            try:
                self.assertTrue(select.select([child.stdout], [], [], 15)[0], "child reached durable boundary")
                task = child.stdout.readline().strip()
                self.assertRegex(task, r"^[a-f0-9]{32}$")
                with self.assertRaisesRegex(TaskFailure, "活动执行进程"):
                    with Recovery.open(root, "A00", inputs, task=task):
                        self.fail("duplicate owner acquired the lease")
            finally:
                child.kill()
                child.wait(timeout=5)
        self.assertEqual(child.returncode, -9)
        return task

    def test_g06_recovers_before_tool_dispatch_with_same_budget_and_owner(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            task = self.stop_at(root, "before-dispatch")
            with self.assertRaisesRegex(TaskFailure, "不匹配"):
                with Recovery.open(root, "B00", INPUTS, task=task):
                    self.fail("cross-case recovery was allowed")
            with Recovery.open(root, "A00", INPUTS, task=task) as recovery:
                self.assertEqual(recovery.state["task"], task)
                self.assertEqual(recovery.budget(), {"modelCalls": 1, "toolDispatches": 0,
                                                     "inputTokens": 19, "outputTokens": 4})
                self.assertLess(recovery.start_runtime(30), 30)
                self.assertEqual(recovery.admit_model(), 2)

    @skipUnless(os.environ.get("FULLSTACK_P1_RUNTIME"), "requires the built WSL runtime")
    def test_g06_python_host_persists_admission_before_real_runtime_dispatch(self):
        runtime = Path(os.environ["FULLSTACK_P1_RUNTIME"])
        with TemporaryDirectory() as directory, Recovery.open(Path(directory), "A00", INPUTS) as recovery:
            counts_at_provider = []

            class Provider(BaseHTTPRequestHandler):
                def do_POST(self):
                    self.rfile.read(int(self.headers["Content-Length"]))
                    counts_at_provider.append(len(json.loads(recovery.path.read_text())["models"]))
                    tool = {"index": 0, "id": "fixture-call", "type": "function",
                            "function": {"name": "execute", "arguments": '{"command":"printf fixture"}'}}
                    chunks = [({"role": "assistant", "tool_calls": [tool]}, None, None),
                              ({}, "tool_calls", {"prompt_tokens": 12, "completion_tokens": 3, "total_tokens": 15})]
                    response = "".join("data: " + json.dumps({"id": "fixture", "object": "chat.completion.chunk",
                        "model": "fixture", "created": 1, "choices": [{"index": 0, "delta": delta,
                        "finish_reason": finish}], "usage": usage}) + "\n\n" for delta, finish, usage in chunks)
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream")
                    self.end_headers()
                    self.wfile.write((response + "data: [DONE]\n\n").encode())

                def log_message(self, format, *args):
                    pass

            for step in range(23):
                self.assertEqual(recovery.admit_model(), step + 1)
            sandbox = Mock()
            sandbox.shell.return_value = (0, b"fixture")
            with HTTPServer(("127.0.0.1", 0), Provider) as server:
                thread = Thread(target=server.serve_forever)
                thread.start()
                try:
                    config = {"MODEL": "fixture", "OPENAI_API_KEY": "fixture", "OPENAI_BASE_URL": f"http://127.0.0.1:{server.server_port}/v1"}
                    with self.assertRaises(TaskFailure) as raised:
                        run_agent(runtime, config, "Run the fixture command once.", sandbox,
                                  Journal(Path(directory)), "A00", timeout=20, recovery=recovery)
                    self.assertEqual(raised.exception.code, "ai.agent_step_limit")
                finally:
                    server.shutdown()
                    thread.join(timeout=5)
            self.assertEqual(counts_at_provider, [24])
            sandbox.shell.assert_called_once()
            self.assertEqual(recovery.budget(), {"modelCalls": 24, "toolDispatches": 1, "inputTokens": 12, "outputTokens": 3})

    def test_g06_known_committed_effect_is_reconciled_by_original_business_key(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            task = self.stop_at(root, "after-commit")
            with Recovery.open(root, "A00", INPUTS, task=task) as recovery:
                with self.assertRaisesRegex(TaskFailure, "已登记"):
                    recovery.admit_tool("PR-17", TOOL)
                with sqlite3.connect(root / "service.sqlite") as target:
                    actual = target.execute("SELECT id, quantity FROM orders WHERE id=?", (TOOL["order"],)).fetchone()
                    self.assertEqual(target.execute("SELECT count(*) FROM orders").fetchone(), (1,))
                self.assertEqual(actual, (TOOL["order"], TOOL["quantity"]))
                recovery.resolve_tool("PR-17", TOOL, actual)
                self.assertFalse(recovery.pending_tools())
            with Recovery.open(root, "A00", INPUTS, task=task) as recovery:
                recovery.resolve_tool("PR-17", TOOL, actual)
                with self.assertRaisesRegex(TaskFailure, "不匹配"):
                    recovery.resolve_tool("PR-17", {**TOOL, "quantity": 5}, actual)
                self.assertEqual(recovery.budget()["toolDispatches"], 1)

    def test_g06_unknown_effect_preserves_candidate_and_run_case_dispatches_nothing(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            task = self.stop_at(root, "unknown")
            with Recovery.open(root, "A00", INPUTS, task=task) as recovery:
                archive, digest = recovery.candidate()
                with self.assertRaisesRegex(TaskFailure, "待核对"):
                    recovery.resolve_tool("PR-17", TOOL, None)
            args = SimpleNamespace(run=root, recover_task=task, resume_from=None, case_seconds=30)
            with patch.multiple(develop, validate_record=Mock(), run_agent=Mock(), Sandbox=Mock()), \
                    patch("run.docker", return_value=(0, b"")):
                self.assertFalse(develop.run_case(args, "A00", IMAGE, {}, ()))
                develop.run_agent.assert_not_called()
                develop.Sandbox.assert_not_called()
            terminal = json.loads((root / "events.jsonl").read_text().splitlines()[-1])
            self.assertEqual((terminal["task"], terminal["code"], terminal["toolDispatches"]),
                             (task, "RECOVERY_OPERATION_UNCERTAIN", 0))
            self.assertEqual(develop.sha256(archive.read_bytes()).hexdigest(), digest)

    @skipUnless(os.environ.get("FULLSTACK_P0_EVIDENCE"), "requires real isolated Docker fixture")
    def test_g06_killed_supervisor_preserves_actual_docker_worktree_then_cleans_it(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            image = fixture_image()
            task = self.stop_at(root, "docker-lost", task_inputs(image))
            owned = ResourceScope("toolbox-fullstack-g06-" + task)
            try:
                self.assertEqual(len(owned.list("container")), 1)
                args = SimpleNamespace(run=root, recover_task=task, resume_from=None, case_seconds=30)
                with patch.object(develop, "run_agent") as model:
                    self.assertFalse(develop.run_case(args, "A00", image, {}, ()))
                    model.assert_not_called()
                owned.confirm()
                with Recovery.open(root, "A00", task_inputs(image), task=task) as recovery:
                    self.assertTrue(recovery.pending_tools())
                    self.assertEqual(recovery.state["owners"], [])
                    forensic = recovery.state["forensic"]
                    worktree = root / "projects" / Path(forensic["name"]).stem
                    self.assertEqual((worktree / "work.txt").read_bytes(), b"partially completed")
                    self.assertNotEqual(forensic["name"], recovery.state["candidate"]["name"])
            finally:
                owned.release(("container", "network", "volume"))

    def test_g09_changed_target_preserves_candidate_receipt_and_unrelated_files(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            original = develop.export_candidate(root, "A00", "first", sample_archive())
            untouched = root / "notes"
            untouched.mkdir()
            (untouched / original.name).write_bytes(b"same-name copy")
            (untouched / "uncommitted.md").write_bytes(b"unrelated local work")
            with Recovery.open(root, "A00", INPUTS) as recovery:
                digest = develop.sha256(original.read_bytes()).hexdigest()
                recovery.seal(original, digest, "done")
                task = recovery.state["task"]
            original.write_bytes(b"external author's replacement")
            args = SimpleNamespace(run=root, recover_task=None, resume_from=original, case_seconds=30)
            with patch.multiple(develop, validate_record=Mock(), run_agent=Mock(), Sandbox=Mock()), \
                    patch("run.docker", return_value=(0, b"")):
                self.assertFalse(develop.run_case(args, "A00", IMAGE, {}, ()))
                develop.run_agent.assert_not_called()
                develop.Sandbox.assert_not_called()
            self.assertEqual(original.read_bytes(), b"external author's replacement")
            self.assertEqual((untouched / original.name).read_bytes(), b"same-name copy")
            self.assertEqual((untouched / "uncommitted.md").read_bytes(), b"unrelated local work")
            durable = json.loads((root / "tasks" / f"{task}.json").read_text())
            self.assertEqual(durable["candidate"]["sha256"], digest)
            self.assertEqual((root / durable["candidate"]["original"]).read_bytes(), sample_archive())
            self.assertEqual(json.loads((root / "events.jsonl").read_text().splitlines()[-1])["code"],
                             "RECOVERY_CANDIDATE_CHANGED")

    def test_g09_sealed_candidate_resumes_judge_only_and_reuses_final_verdict(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            candidate = develop.export_candidate(root, "A00", "first", sample_archive())
            digest = develop.sha256(candidate.read_bytes()).hexdigest()
            with Recovery.open(root, "A00", INPUTS) as recovery:
                task = recovery.state["task"]
                recovery.seal(candidate, digest, "done")
            args = SimpleNamespace(run=root, recover_task=task, resume_from=None, case_seconds=30)
            judge = Mock(return_value=True)
            with patch.multiple(develop, validate_record=Mock(), judge=judge, Sandbox=Mock(), run_agent=Mock()), \
                    patch("run.docker", return_value=(0, b"")):
                self.assertTrue(develop.run_case(args, "A00", IMAGE, {}, ()))
                self.assertTrue(develop.run_case(args, "A00", IMAGE, {}, ()))
                develop.run_agent.assert_not_called()
            judge.assert_called_once()
            self.assertEqual(judge.call_args.args[-1], digest)
            events = [json.loads(line) for line in (root / "events.jsonl").read_text().splitlines()]
            outcomes = [event for event in events if event["kind"] == "pilot" and event["level"] != "running"]
            self.assertEqual(len(outcomes), 1)


if __name__ == "__main__":
    interrupted_worker(Path(sys.argv[1]), sys.argv[2])


class DevelopmentAccountingTests(TestCase):
    def test_completion_driven_removes_caps_but_still_requires_unique_operations(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            with Recovery.open(root, "B00", "completion-driven") as recovery:
                for number in range(30):
                    step = recovery.admit_model(fixed=False)
                    recovery.model_usage(step, 7000, 500)
                    recovery.admit_tool(str(number), TOOL, fixed=False)
                    recovery.resolve_tool(str(number), TOOL, {"exit": 0})
                self.assertEqual(recovery.budget(), {
                    "modelCalls": 30, "toolDispatches": 30, "inputTokens": 210000, "outputTokens": 15000
                })
                self.assertFalse(recovery.pending_tools())
                with self.assertRaises(TaskFailure):
                    recovery.admit_tool("0", TOOL, fixed=False)
                with self.assertRaises(TaskFailure):
                    recovery.admit_model()
