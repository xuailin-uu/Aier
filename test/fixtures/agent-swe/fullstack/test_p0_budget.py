"""G03, G04 and G10 budget receipt and journal regressions."""

import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock

from events import Journal
from execution_evidence import Deadline
from run import TaskFailure, run_agent
from serve import Snapshot


class BudgetEvidenceTests(TestCase):
    def test_g03_wall_clock_reaps_a_real_child(self):
        with subprocess.Popen([sys.executable, "-c", "from time import sleep; sleep(60)"]) as child:
            with Deadline(child, 0.1) as deadline:
                self.assertNotEqual(child.wait(timeout=5), 0)
            self.assertEqual(deadline.budget[0]["dimension"], "wall_clock")
    def test_g03_wall_clock_escalates_and_retains_the_boundary(self):
        child = Mock()
        child.poll.return_value = None
        child.wait.side_effect = subprocess.TimeoutExpired("synthetic", 1)
        clock = iter([10.0, 12.25])
        deadline = Deadline(child, 2, clock=lambda: next(clock))
        deadline.stop()
        child.terminate.assert_called_once()
        child.kill.assert_called_once()
        self.assertEqual(deadline.budget, [{"dimension": "wall_clock", "used": 2250, "limit": 2000}])

    def test_g03_in_flight_tool_shares_remaining_wall_budget(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            root.joinpath("node").symlink_to(sys.executable)
            root.joinpath("runtime.mjs").write_text(
                "import json, sys, time\n"
                "sys.stdin.readline()\n"
                "print(json.dumps({'type':'sandboxRequest','name':'execute','callId':'first','id':'tool',"
                "'arguments':{'operation':'run','command':'sleep 20'}}), flush=True)\n"
                "time.sleep(20)\n"
            )
            sandbox = Mock()

            def expires(command, timeout):
                self.assertGreater(timeout, 0)
                self.assertLess(timeout, 0.8)
                with self.assertRaises(subprocess.TimeoutExpired):
                    subprocess.run([sys.executable, "-c", "from time import sleep; sleep(20)"], timeout=timeout)
                raise TaskFailure("COMMAND_TIMEOUT", "synthetic tool exceeded remaining time")

            sandbox.shell.side_effect = expires
            config = {"MODEL": "fixture", "OPENAI_BASE_URL": "http://127.0.0.1", "OPENAI_API_KEY": "fixture"}
            with self.assertRaises(TaskFailure) as raised:
                run_agent(root, config, "fixture", sandbox, Journal(root), "A00", timeout=0.8)
            self.assertEqual(raised.exception.code, "AGENT_DEADLINE")
            sandbox.shell.assert_called_once()
            self.assertEqual(Snapshot(root).snapshot()["faults"][0]["budget"][0]["dimension"], "wall_clock")

    def test_g04_duplicate_unknown_and_distinct_retry_receipts(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            for attempt in ("first", "retry"):
                journal = Journal(root, attempt=attempt)
                journal.emit("A00", "模型请求", "running", "已派发", kind="modelDispatch", step=1)
                journal.emit("A00", "模型请求", "running", "已派发", kind="modelDispatch", step=2)
                journal.emit("A00", "用量", "info", "还未收到", kind="usage", step=1)
                journal.emit("A00", "用量", "info", "实耗", kind="usage", step=1, input=10, output=4)
                journal.emit("A00", "用量", "info", "重复终态", kind="usage", step=1, input=10, output=4)
                journal.emit("A00", "工具", "error", "派发前拒绝", kind="toolRejected", step=3)
            snapshot = Snapshot(root).snapshot()
            self.assertEqual(snapshot["tokens"], {"input": 20, "output": 8})
            self.assertEqual(snapshot["usageCoverage"], {"observed": 4, "known": 2, "unknown": 2})

    def test_g10_typed_evidence_survives_projection_without_raw_credentials(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            journal = Journal(root, ["fixture-key-do-not-publish"], "attempt")
            journal.emit("A00", "预算停止", "error", "停止", code="ai.agent_step_limit",
                         detail="Bearer fixture-key-do-not-publish\n" + "noise " * 1200,
                         budget=[{"dimension": "output_tokens", "used": 10001, "limit": 10000}])
            journal.emit("A00", "预算停止", "error", "未知", budget=[{"dimension": "fixture-key-do-not-publish"}])
            with journal.path.open("ab") as log:
                log.write(b'{"incomplete":')
            snapshot = Snapshot(root).snapshot()
            first = snapshot["faults"][1]
            self.assertEqual(first["budget"], [{"dimension": "output_tokens", "used": 10001, "limit": 10000}])
            self.assertNotIn("budget", snapshot["faults"][0])
            self.assertNotIn("fixture-key-do-not-publish", json.dumps(snapshot))
