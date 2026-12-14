from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock

from candidate_loop import Candidate, run_candidate_loop
from run import TaskFailure


class CandidateRepairTests(TestCase):
    def setUp(self):
        workspace = TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name)
        self.first = self.candidate("initial")
        self.second = self.candidate("fixed")
        self.persist = Mock()
        self.state = {}
        self.policy = {"docs": "Supply usage docs", "routes": "Expose a public route"}

    def candidate(self, content):
        path = self.root / content
        path.write_text(content)
        return Candidate(path, sha256(path.read_bytes()).hexdigest())

    def execute(self, judge, improve, enabled=True):
        return run_candidate_loop(self.first, judge, improve, self.policy, self.state,
                                  self.persist, enabled=enabled, remaining=lambda: 100)

    def test_failed_verdict_triggers_fresh_sealed_judgement_with_allowlisted_feedback(self):
        judge = Mock(side_effect=[
            {"checks": {"docs": {"state": "failed", "detail": "hidden judge text"},
                        "routes": {"state": "blocked", "prerequisites": ["docs"]}}},
            {"checks": {"docs": {"state": "passed"}, "routes": {"state": "passed"}}},
        ])
        improve = Mock(return_value=self.second)
        result = self.execute(judge, improve)
        self.assertTrue(result["passed"])
        self.assertEqual(result["rounds"][0]["checks"], {"docs": "failed", "routes": "blocked"})
        improve.assert_called_once_with(self.first, ("Supply usage docs",), 1)
        self.assertEqual(judge.call_args_list[1].args, (self.second, 1))

    def test_control_and_infrastructure_errors_never_dispatch_repair(self):
        repair = Mock()
        self.assertEqual(self.execute(Mock(return_value={"checks": {"docs": {"state": "error"}}}), repair)
                         ["reason"], "judge_error")
        self.state.clear()
        self.assertEqual(self.execute(Mock(return_value={"checks": {"docs": {"state": "failed"}}}), repair, False)
                         ["reason"], "feedback_disabled")
        repair.assert_not_called()

    def test_repeated_failures_stop_and_retain_both_independent_results(self):
        judge = Mock(return_value={"checks": {"docs": {"state": "failed"}}})
        result = self.execute(judge, Mock(return_value=self.second))
        self.assertEqual(result["reason"], "no_new_verification")
        self.assertEqual(len(result["rounds"]), 2)

    def test_changed_judge_contract_rejects_candidate(self):
        judge = Mock(side_effect=[{"checks": {"docs": {"state": "failed"}}},
                                  {"checks": {"other": {"state": "passed"}}}])
        with self.assertRaisesRegex(TaskFailure, "独立判题检查集合发生变化"):
            self.execute(judge, Mock(return_value=self.second))

    def test_existing_verdict_is_reused_and_verified_against_candidate(self):
        original = Mock(return_value={"checks": {"docs": {"state": "failed"}}})
        self.execute(original, Mock(), False)
        readback = Mock()
        self.execute(readback, Mock(), False)
        readback.assert_not_called()
        self.first.archive.write_text("modified")
        with self.assertRaisesRegex(TaskFailure, "候选与封存摘要不一致"):
            self.execute(readback, Mock(), False)
