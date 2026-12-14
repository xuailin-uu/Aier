"""G07/G08 resource isolation, cancellation and cleanup evidence."""

from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase, skipUnless
from unittest.mock import Mock, patch
from uuid import uuid4

import develop
from events import Journal
from preflight import REVISION
from run import ResourceScope, Sandbox, TaskFailure, docker, require
from test_p0_verdict import sample_archive


class CleanupTests(TestCase):
    def test_g07_lost_create_reply_releases_exact_id_without_removing_replacement_by_name(self):
        scope = ResourceScope("trial-fixture", "workspace")
        owned = "a" * 64
        removal = []

        def engine(*args, **kwargs):
            if args[0] == "create":
                raise TaskFailure("COMMAND_TIMEOUT", "engine reply lost after create")
            if args[0] == "ps":
                self.assertIn("label=tools.desktop.fullstack.lease=trial-fixture/workspace", args)
                return 0, b"" if removal else owned.encode()
            self.assertEqual(args, ("rm", "-f", "-v", owned))
            removal.append(args[-1])
            return 0, b""

        with patch("run.docker", side_effect=engine):
            with self.assertRaisesRegex(TaskFailure, "reply lost"):
                scope.create("create", *scope.creation_labels())
            scope.release(("container",))
            scope.release(("container",))
        self.assertEqual(removal, [owned])

    def test_g08_pass_requires_real_cleanup_confirmation_after_transient_engine_failure(self):
        for failures, expected in [(0, "passed"), (1, "passed"), (3, "blocked")]:
            with self.subTest(failures=failures), TemporaryDirectory() as directory:
                root = Path(directory)
                args = SimpleNamespace(run=root, resume_from=None, feedback=None, runtime=None, case_seconds=30)
                sandbox = Mock()
                sandbox.archive.return_value = sample_archive()
                remaining = failures

                def engine(*command, **kwargs):
                    nonlocal remaining
                    if remaining:
                        remaining -= 1
                        return 1, b"synthetic engine temporarily unavailable"
                    return 0, b""

                with patch.multiple(develop, Sandbox=Mock(return_value=sandbox), validate_record=Mock(),
                                    admit=Mock(), run_agent=Mock(return_value={"requests": 1, "toolCalls": 1}),
                                    judge=Mock(return_value=True)), patch("run.docker", side_effect=engine):
                    passed = develop.run_case(args, "A00", {"image": "fixture", "id": "frozen", "preflight": "ok"}, {}, ())
                rows = [json.loads(line) for line in (root / "events.jsonl").read_text().splitlines()]
                terminal = [row for row in rows if row["kind"] == "pilot" and row["level"] != "running"]
                self.assertEqual(len(terminal), 1)
                self.assertEqual(terminal[0]["level"], expected)
                self.assertEqual(terminal[0]["result"]["acceptance"], "passed")
                self.assertEqual(passed, expected == "passed")
                self.assertEqual(any(row.get("code") == "TASK_CLEANUP_CONFIRMED" for row in rows), failures == 1)
                if failures == 3:
                    self.assertEqual(terminal[0]["result"]["cleanup"], "pending")
                    self.assertEqual(terminal[0]["code"], "TASK_CLEANUP_PENDING")


@skipUnless(os.environ.get("FULLSTACK_P0_EVIDENCE"), "requires a task-owned Docker evidence directory")
class DockerCleanupTests(TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = Path(os.environ["FULLSTACK_P0_EVIDENCE"])
        cls.record = json.loads((cls.root / f"images-{REVISION}.json").read_text())["A00"]

    @contextmanager
    def workspace(self, name, network="none", env=()):
        sandbox = Sandbox(name, self.record["image"], network, env)
        try:
            sandbox.start(expected_image=self.record["id"])
            yield sandbox
        finally:
            sandbox.close()

    def test_g07_similarly_named_parallel_trials_keep_their_own_sidecars_and_listener(self):
        first = "toolbox-fullstack-g07-" + uuid4().hex[:10]
        second = first + "-peer"
        journal = Journal(self.root, attempt=first)
        # This fixture creates the listener itself and keeps its ID outside either trial's ownership.
        listener = require(*docker("create", "--name", first + "-listener", "--network", "none", "--user", "65534:65534",
                                   "--read-only", "--cap-drop=ALL", "--memory", "128m", "--pids-limit", "32",
                                   "--entrypoint", "python", self.record["id"], "-m", "http.server", "48901",
                                   "--bind", "127.0.0.1"), "创建独立监听器").decode().strip()
        try:
            require(*docker("start", listener), "启动独立监听器")
            with ExitStack() as other:
                network, env = other.enter_context(develop.database_network(second, "C00", journal))
                peer = other.enter_context(self.workspace(second, network, env))
                with develop.database_network(first, "C00", journal) as (network, env):
                    with self.workspace(first, network, env):
                        self.assertEqual(len(ResourceScope(first).list("container")), 3)
                    self.assertEqual(len(ResourceScope(first).list("container")), 2)
                    old_filter = require(*docker("ps", "-aq", "--filter", f"name={first}"), "复现旧前缀查询")
                    self.assertGreater(len(old_filter.splitlines()), 2)
                    (self.root / "before/G07-prefix-lookup.log").write_text(
                        f"legacy_prefix_matches={len(old_filter.splitlines())}, actual_owner_sidecars=2\n"
                    )
                    redis = require(*docker("exec", first + "-redis", "redis-cli", "ping"), "核对首题 Redis 仍可用")
                    self.assertEqual(redis.strip(), b"PONG")
                ResourceScope(first).confirm()
                self.assertEqual(len(ResourceScope(second).list("container")), 3)
                require(*peer.shell("test -d .git"), "核对并行试次工作区仍可用")
                require(*docker("exec", listener, "python", "-c",
                                "import socket; socket.create_connection(('127.0.0.1',48901),2).close()"),
                        "核对另一所有者的监听器仍可用")
            ResourceScope(second).confirm()
        finally:
            require(*docker("rm", "-f", "-v", listener), "由测试回收它单独持有的监听器")

    def test_g08_success_timeout_and_cancel_leave_no_resources(self):
        for mode in ("success", "timeout", "cancel"):
            with self.subTest(mode=mode):
                owner = "toolbox-fullstack-g08-" + uuid4().hex[:10]
                job = SimpleNamespace(run=self.root, resume_from=None, feedback=None, runtime=None, case_seconds=30)

                def admitted(sandbox, marker, case, image):
                    sandbox.start(expected_image=self.record["id"])

                def run_agent(runtime, config, prompt, sandbox, journal, case, **kwargs):
                    if mode == "cancel":
                        raise KeyboardInterrupt
                    if mode == "timeout":
                        code, _ = sandbox.shell("sleep 20", timeout=7)
                        self.assertEqual(code, 124)
                        raise TaskFailure("EXEC_TIMEOUT", "fixture process missed deadline")
                    require(*sandbox.shell("printf 'candidate' > README.md"), "写入最小候选")
                    return {"requests": 1, "toolCalls": 1}

                with patch.multiple(develop, admit=admitted, run_agent=run_agent, judge=Mock(return_value=True)), \
                        patch.object(develop, "uuid4", return_value=SimpleNamespace(hex=owner.removeprefix("toolbox-fullstack-g08-"))):
                    if mode == "cancel":
                        with self.assertRaises(KeyboardInterrupt):
                            develop.run_case(job, "A00", self.record, {}, ())
                    else:
                        self.assertEqual(develop.run_case(job, "A00", self.record, {}, ()), mode == "success")
                attempt = owner.rsplit("-", 1)[1]
                for name in ("toolbox-fullstack-a00-" + attempt, "toolbox-fullstack-a00-" + attempt + "-judge"):
                    ResourceScope(name).confirm()
                rows = [json.loads(line) for line in (self.root / "events.jsonl").read_text().splitlines()]
                end = [row for row in rows if row.get("attempt") == attempt and row["kind"] == "pilot" and row["level"] != "running"]
                self.assertEqual(len(end), 1)
                self.assertEqual(end[0]["result"]["cleanup"], "released")
                self.assertEqual(end[0]["level"], {"success": "passed", "timeout": "error", "cancel": "blocked"}[mode])
