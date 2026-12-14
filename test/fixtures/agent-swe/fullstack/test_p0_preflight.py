"""G01/G02 regression checks against the real, isolated prepared toolchain."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
from types import SimpleNamespace
from unittest import TestCase, skipUnless
from unittest.mock import patch
from uuid import uuid4

import develop
from preflight import CACHE_RECEIPT, REVISION, git_probe, probe
from run import Sandbox, TaskFailure, require


@skipUnless(os.environ.get("FULLSTACK_P0_EVIDENCE"), "requires a task-owned Docker evidence directory")
class PreflightTests(TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = Path(os.environ["FULLSTACK_P0_EVIDENCE"])
        cls.fixtures = json.loads((cls.root / f"images-{REVISION}.json").read_text())

    @contextmanager
    def sandbox(self):
        record = self.fixtures["A00"]
        sandbox = Sandbox("toolbox-fullstack-g01-" + uuid4().hex[:10], record["image"])
        try:
            sandbox.start(expected_image=record["id"])
            sandbox.verify(self.root / "events.jsonl")
            yield sandbox
        finally:
            sandbox.close()

    def test_g01_all_profiles_admit_in_fresh_sandbox(self):
        from preflight import admit
        for case, record in self.fixtures.items():
            with self.subTest(case=case):
                with develop.database_network("toolbox-fullstack-g01-" + uuid4().hex[:10], case,
                                              develop.Journal(self.root)) as (network, env):
                    sandbox = Sandbox("toolbox-fullstack-g01-" + uuid4().hex[:10], record["image"], network, env)
                    try:
                        admit(sandbox, self.root / "events.jsonl", case, record)
                        self.assertEqual(probe(sandbox, "EMPTY", "git status --porcelain"), "")
                    finally:
                        sandbox.close()
        self.assertEqual(set(self.fixtures), {"A00", "B00", "C00"})

    def test_g01_missing_package_is_detected_by_real_frozen_install(self):
        with self.sandbox() as sandbox:
            code, output = sandbox.shell(
                "set -e; cp /opt/bench/react/package.json /opt/bench/react/pnpm-lock.yaml "
                "/opt/bench/pnpm-workspace.yaml .; "
                "pnpm install --offline --frozen-lockfile --store-dir=/testbed/empty-store"
            )
            self.assertNotEqual(code, 0)
            self.assertIn(b"ERR_PNPM_NO_OFFLINE_TARBALL", output)
            (self.root / "G01-missing-package.log").write_bytes(output)

    def test_g01_missing_proof_and_stale_record_do_not_dispatch_model(self):
        args = SimpleNamespace(run=self.root, resume_from=None, feedback=None)
        start = Sandbox.start

        def without_proof(sandbox, *a, **kw):
            result = start(sandbox, *a, **kw)
            require(*sandbox.shell(f"rm {CACHE_RECEIPT}"), "去掉本试次的校验记录")
            return result

        frozen = self.fixtures["A00"]
        with patch.object(develop, "run_agent", side_effect=AssertionError("发题前短路失败")) as model:
            self.assertFalse(develop.run_case(args, "A00", {**frozen, "preflight": "stale"}, {}, ()))
            with patch.object(Sandbox, "start", without_proof):
                self.assertFalse(develop.run_case(args, "A00", frozen, {}, ()))
            model.assert_not_called()
        events = [json.loads(line) for line in (self.root / "events.jsonl").read_text().splitlines()]
        for code in ("PREFLIGHT_RECORD", "PREFLIGHT_PNPM_PROOF"):
            event = next(row for row in reversed(events) if row.get("code") == code)
            self.assertEqual((event["level"], event["modelDispatches"], event["toolDispatches"]), ("blocked", 0, 0))

    def test_g02_empty_and_frozen_git_baselines(self):
        with self.sandbox() as sandbox:
            git_probe(sandbox)
            commit = probe(sandbox, "FIXTURE",
                           "git -c user.name=Fixture -c user.email=fixture@local commit -qm baseline --allow-empty "
                           "&& git rev-parse HEAD")
            git_probe(sandbox, commit)
            with self.assertRaisesRegex(TaskFailure, "GIT_BASELINE"):
                git_probe(sandbox, "0" * 40)
            with self.assertRaisesRegex(TaskFailure, "GIT_BASELINE"):
                git_probe(sandbox)
            with self.assertRaisesRegex(TaskFailure, "TOOLS"):
                probe(sandbox, "TOOLS", "command -v g02-nonexistent-interpreter")

    def test_g02_wrong_working_directory_and_permission_are_rejected(self):
        from run import docker as engine
        with self.sandbox() as sandbox:
            for field, value in [("WorkingDir", "/tmp"), ("User", "0:0")]:
                with self.subTest(field=field):
                    def different_config(*args, **kwargs):
                        code, output = engine(*args, **kwargs)
                        if args[0] == "inspect":
                            record = json.loads(output)
                            record[0]["Config"][field] = value
                            output = json.dumps(record).encode()
                        return code, output

                    with patch("run.docker", side_effect=different_config):
                        with self.assertRaises(TaskFailure) as raised:
                            sandbox.verify(self.root / "events.jsonl")
                        self.assertEqual(raised.exception.code, "ISOLATION_CONFIGURATION_MISMATCH")
