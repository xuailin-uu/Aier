from unittest import TestCase

from evidence_gate import EvidenceGate, require_equal


class OutcomeGateTests(TestCase):
    def test_build_failure_does_not_hide_server_and_data_defects(self):
        gate = EvidenceGate()
        gate.check("frontend-build", lambda: require_equal(1, 0))
        gate.check("database-migration", lambda: "v2")
        gate.check("browser", lambda: self.fail("a missing build cannot be browsed"), after=("frontend-build",))
        gate.check("data-workflow", lambda: require_equal(2, 1), after=("database-migration",))
        self.assertEqual(gate.summary()["counts"], {"passed": 1, "failed": 2, "blocked": 1, "error": 0})
        self.assertFalse(gate.summary()["passed"])

    def test_missing_service_is_distinct_from_a_product_failure(self):
        gate = EvidenceGate()
        def engine():
            raise OSError("sandbox unavailable")
        gate.check("engine", engine)
        gate.check("service", lambda: self.fail("unavailable engine"), after=("engine",))
        gate.check("sealed-candidate", lambda: "sha256")
        self.assertEqual(gate.summary()["counts"], {"passed": 1, "failed": 0, "blocked": 1, "error": 1})
