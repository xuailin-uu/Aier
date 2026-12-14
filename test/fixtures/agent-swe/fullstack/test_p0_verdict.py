"""G05/G08 candidate, independent acceptance and terminal-state controls."""

from contextlib import contextmanager
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
from shlex import quote
import tarfile
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase, skipUnless
from unittest.mock import Mock, patch
from uuid import uuid4

import develop
from events import Journal
from preflight import REVISION
from run import Sandbox, TaskFailure, require
from serve import Snapshot


HTTP_FIXTURE = """
from http.server import BaseHTTPRequestHandler, HTTPServer, SimpleHTTPRequestHandler
from functools import partial
from threading import Thread
from sys import argv

class API(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200 if self.path == '/api/health' else 401)
        self.end_headers()
        self.wfile.write(b'{"status":"ok"}')

frontend = HTTPServer(('127.0.0.1', 5173), partial(SimpleHTTPRequestHandler, directory=argv[1]))
api = HTTPServer(('127.0.0.1', 8080), API)
Thread(target=frontend.serve_forever, daemon=True).start()
api.serve_forever()
"""


def sample_archive(file=True):
    content = BytesIO()
    with tarfile.open(fileobj=content, mode="w") as archive:
        root = tarfile.TarInfo(".")
        root.type = tarfile.DIRTYPE
        archive.addfile(root)
        entry = tarfile.TarInfo("README.md" if file else "docs")
        if file:
            entry.size = 3
            archive.addfile(entry, BytesIO(b"doc"))
        else:
            entry.type = tarfile.DIRTYPE
            archive.addfile(entry)
    return content.getvalue()


class VerdictTests(TestCase):
    def test_failed_backend_test_discovery_does_not_hide_a_bootable_application(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            candidate = develop.export_candidate(root, "A00", "fixture", sample_archive())
            sandbox = Mock()
            sandbox.shell.return_value = (0, b'<testsuite tests="0"/>')
            verify_relations = Mock(return_value=True)
            with patch.object(develop, "verify_relational_tables", verify_relations):
                self.assertFalse(develop.judge(sandbox, "A00", candidate, Journal(root)))
            verify_relations.assert_called_once()
            summary = next(event for event in map(json.loads, (root / "events.jsonl").read_text().splitlines())
                           if event["stage"] == "独立验证汇总")
            self.assertEqual(summary["result"]["checks"]["后端测试"]["state"], "failed")
            self.assertEqual(summary["result"]["checks"]["HTTP 独立验证"]["state"], "passed")

    def test_g05_requires_actual_tests_and_existing_regression_suite(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            archive = develop.export_candidate(root, "A00", "fixture", sample_archive())
            digest = sha256(archive.read_bytes()).hexdigest()
            for failure, passed in [(None, True), ("missing_files", False), ("zero_tests", False),
                                    ("failed_regression", False)]:
                with self.subTest(failure=failure):
                    sandbox = Mock()
                    sandbox.load_archive.return_value = digest

                    def shell(command, **kwargs):
                        if "missing=0" in command and failure == "missing_files":
                            return 1, b"missing: scripts/start.sh"
                        if "python -m pytest" in command and failure == "failed_regression":
                            return 1, b"FAIL test_existing_workflow"
                        if "cat /tmp/judge-junit.xml" in command:
                            tests = 0 if failure == "zero_tests" else 2
                            return 0, f'<testsuite tests="{tests}" skipped="0"/>'.encode()
                        return 0, b"ok"

                    sandbox.shell.side_effect = shell
                    with patch.object(develop, "verify_relational_tables", return_value=True):
                        for _ in range(2):
                            self.assertEqual(develop.judge(sandbox, "A00", archive, Journal(root), digest), passed)
                    self.assertEqual(sandbox.load_archive.call_count, 2)
                    sandbox.load_archive.assert_called_with(archive, digest)
            with self.assertRaisesRegex(TaskFailure, "无源文件"):
                develop.export_candidate(root, "A00", "empty", sample_archive(file=False))
            with patch("run.docker") as engine:
                with self.assertRaisesRegex(TaskFailure, "摘要"):
                    Sandbox("fixture", "image").load_archive(archive, "0" * 64)
                engine.assert_not_called()

    def test_g05_failed_agent_retains_passing_candidate_and_publishes_after_cleanup(self):
        timeline = []

        @contextmanager
        def network(name, case, journal):
            yield "none", ()
            timeline.append("network closed")

        with TemporaryDirectory() as directory:
            root = Path(directory)
            args = SimpleNamespace(run=root, resume_from=None, feedback=None, runtime=None, case_seconds=30)
            sandbox = Mock()
            sandbox.archive.return_value = sample_archive()
            sandbox.close.side_effect = lambda: timeline.append("sandbox closed")
            with patch.multiple(develop, Sandbox=Mock(return_value=sandbox), database_network=network,
                                validate_record=Mock(), admit=Mock(),
                                run_agent=Mock(side_effect=TaskFailure("AGENT_FAILED", "fixture")),
                                judge=Mock(return_value=True)), patch("run.docker") as engine:
                engine.side_effect = lambda *a, **kw: (timeline.append("verified empty") or 0, b"")
                self.assertFalse(develop.run_case(args, "A00", {"image": "sandbox", "id": "frozen", "preflight": "ok"}, {}, ()))
            events = [json.loads(line) for line in (root / "events.jsonl").read_text().splitlines()]
            self.assertEqual(timeline[:4], ["sandbox closed", "network closed", "sandbox closed", "network closed"])
            self.assertEqual(timeline[-1], "verified empty")
            terminal = [event for event in events if event["kind"] == "pilot" and event["level"] != "running"]
            self.assertEqual(len(terminal), 1)
            self.assertEqual(events[-2]["stage"], "资源回收")
            self.assertEqual(terminal[0]["level"], "error")
            self.assertEqual(terminal[0]["result"], {"execution": "failed", "acceptance": "passed",
                                                     "cleanup": "released", "candidate": sha256(sample_archive()).hexdigest()})

    def test_g08_pending_cleanup_blocks_pass_and_old_events_do_not_replace_new_attempt(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            old, new = (Journal(root, attempt=item) for item in ("old", "new"))
            old.emit("A00", "隔离开发", "running", "开始", kind="pilot")
            new.emit("A00", "隔离开发", "running", "开始", kind="pilot")
            verdict = develop.Verdict("done", "passed", candidate="frozen")
            self.assertFalse(verdict.publish(old, "A00"))
            current = Snapshot(root).snapshot()
            self.assertEqual([event["attempt"] for event in current["active"]], ["new"])
            case = next(item for item in current["cases"] if item["id"] == "A00")
            self.assertEqual(case["status"], "running")
            self.assertTrue(develop.Verdict("done", "passed", "released", "frozen").publish(new, "A00"))
            new.emit("A00", "隔离开发", "running", "迟到的中间事件", kind="pilot")
            current = Snapshot(root).snapshot()
            case = next(item for item in current["cases"] if item["id"] == "A00")
            self.assertEqual((case["status"], case["verdict"]["cleanup"], current["active"]), ("passed", "released", []))


@skipUnless(os.environ.get("FULLSTACK_P0_EVIDENCE"), "requires a task-owned Docker evidence directory")
class HttpJudgeTests(TestCase):
    def test_g05_rebuilds_same_sealed_candidate_in_two_fresh_containers(self):
        root = Path(os.environ["FULLSTACK_P0_EVIDENCE"])
        record = json.loads((root / f"images-{REVISION}.json").read_text())["A00"]
        attempt = uuid4().hex[:12]
        sandbox = Sandbox("toolbox-fullstack-g05-source-" + attempt, record["image"])
        schema = "\n".join(f"CREATE TABLE fixture_{index}(id INTEGER PRIMARY KEY);" for index in range(8))
        sqlite_setup = "import sqlite3; sqlite3.connect('backend/fixture.db').executescript(" + repr(schema) + ")"
        launch = f"set -e\npython -c {quote(sqlite_setup)}\nexec python backend/server.py frontend/dist\n"
        try:
            sandbox.start(expected_image=record["id"])
            require(*sandbox.shell(
                "set -e; mkdir -p frontend/src backend scripts docs tests/backend; "
                "printf 'acceptance control\\n' > README.md; touch .env.example .gitignore; "
                "cp /opt/bench/react/package.json /opt/bench/react/pnpm-lock.yaml "
                "/opt/bench/pnpm-workspace.yaml frontend/; "
                "printf '%s' '<div id=\"app\"></div><script type=\"module\" src=\"/src/main.ts\"></script>' > frontend/index.html; "
                "printf '%s' '{\"include\":[\"src\"],\"compilerOptions\":{\"skipLibCheck\":true}}' > frontend/tsconfig.json; "
                "printf '%s' 'document.body.textContent = \"Acceptance control\";' > frontend/src/main.ts; "
                "printf '%s\\n' 'def test_fixture(): assert 42 > 0' > tests/backend/test_fixture.py; "
                f"printf '%s' {quote(HTTP_FIXTURE)} > backend/server.py; "
                f"printf '%s' {quote(launch)} > scripts/start.sh"
            ), "创建合成正向候选")
            data = sandbox.archive()
            artifact = develop.export_candidate(root, "A00", "g05-" + attempt, data)
        finally:
            sandbox.close()
        digest = sha256(data).hexdigest()
        for index in range(2):
            name = f"toolbox-fullstack-g05-fresh-{attempt}-{index}"
            sandbox = Sandbox(name, record["image"])
            try:
                sandbox.start(expected_image=record["id"])
                sandbox.verify(root / "events.jsonl")
                self.assertTrue(develop.judge(sandbox, "A00", artifact, Journal(root, attempt=name), digest))
            finally:
                sandbox.close()

    def test_g05_real_backend_runner_requires_a_passing_regression(self):
        root = Path(os.environ["FULLSTACK_P0_EVIDENCE"])
        record = json.loads((root / f"images-{REVISION}.json").read_text())["A00"]
        sandbox = Sandbox("toolbox-fullstack-g05-" + uuid4().hex[:10], record["image"])
        try:
            sandbox.start(expected_image=record["id"])
            require(*sandbox.shell("mkdir -p tests/backend backend"), "创建合成测试目录")
            journal = Journal(root, attempt=sandbox.name)
            for source, expected in [("def test_existing_flow(): assert 1 == 1", True),
                                     ("# Test removed", False), ("def test_existing_flow(): assert 1 == 2", False)]:
                with self.subTest(source=source):
                    require(*sandbox.shell(f"printf '%s\\n' {quote(source)} > tests/backend/test_fixture.py"), "设置合成测试")
                    self.assertEqual(develop.verify_backend_tests(sandbox, "A00", journal), expected)
        finally:
            sandbox.close()

    def test_g05_served_html_and_bundle_are_the_built_candidate(self):
        root = Path(os.environ["FULLSTACK_P0_EVIDENCE"])
        record = json.loads((root / f"images-{REVISION}.json").read_text())["A00"]
        sandbox = Sandbox("toolbox-fullstack-g05-" + uuid4().hex[:10], record["image"])
        try:
            sandbox.start(expected_image=record["id"])
            require(*sandbox.shell(
                "set -e; mkdir -p frontend/dist/assets; "
                "printf '%s' '<script type=\"module\" src=\"/assets/index-fixture.js\"></script>' > frontend/dist/index.html; "
                "printf '%s' 'candidate' > frontend/dist/assets/index-fixture.js; cp -a frontend/dist served; "
                f"python -c {quote(HTTP_FIXTURE)} served >/tmp/g05-http.log 2>&1 &"
            ), "启动独立 HTTP 验收的微型 fixture")
            command = f"node --input-type=module -e {quote(develop.HTTP_JUDGE)}"
            require(*sandbox.shell(f"for n in $(seq 1 8); do {command} && exit 0; sleep 1; done; exit 1", timeout=25),
                    "构建内容和接口控制组")
            code, output = sandbox.shell(f"printf wrong > served/assets/index-fixture.js; {command}")
            self.assertNotEqual(code, 0)
            self.assertIn(b"frontend_bundle_mismatch", output)
            code, output = sandbox.shell(f"printf wrong > served/index.html; {command}")
            self.assertNotEqual(code, 0)
            self.assertIn(b"frontend_candidate_mismatch", output)
        finally:
            sandbox.close()
