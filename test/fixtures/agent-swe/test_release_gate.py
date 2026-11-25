"""Recompute the release decision from saved command output and the frozen answer key."""
import hashlib
import json
from pathlib import Path
import unittest


FIXTURES = Path(__file__).resolve().parent
REPORTS = FIXTURES.parents[2] / "docs/measurements/agent-swe-2026-11-25"


def completed(receipt):
    return receipt["exitCode"] == 0 and receipt["error"] is None


def matches(receipt, sample):
    stdout = receipt["stdout"].replace("\r\n", "\n").removesuffix("\n")
    return completed(receipt) and stdout == sample["stdout"]


class ReleaseGateTest(unittest.TestCase):
    def test_archived_run_matches_outputs(self):
        self.verify_results("t07-gate.json")

    def test_native_run_matches_outputs(self):
        self.verify_results("t07-native-gate.json")

    def verify_results(self, filename):
        gate = json.loads((REPORTS / filename).read_bytes())
        lines = (REPORTS / gate["run"]).read_text(encoding="utf-8").splitlines()
        header, *rows, summary = map(json.loads, lines)
        bank = (FIXTURES / "t07-v1.json").read_bytes()
        revision = (FIXTURES / "t07-v2.json").read_bytes()
        self.assertEqual(header["bankSha256"], hashlib.sha256(bank + revision).hexdigest())
        self.assertEqual((header["suite"], header["model"], header["run"]),
                         (gate["suite"], gate["model"], "live"))
        cases = json.loads(bank)
        self.assertEqual([r["caseId"] for r in rows], [c["id"] for c in cases])
        self.assertEqual(len(set(row["taskId"] for row in rows)), len(cases))
        executed = accurate = assertions = scripts = 0
        for case, row in zip(cases, rows):
            evidence = row["evidence"]
            observations = evidence.get("observations", [])
            if evidence.get("status") != "completed" or len(evidence.get("calls", [])) != 1:
                self.assertFalse(row["passed"])
                continue
            if not observations or not isinstance(observations, list):
                self.assertFalse(row["passed"])
                continue
            samples = case["samples"]
            self.assertEqual(json.loads(evidence["calls"][0]["output"]), observations[0])
            if case["id"].startswith("S"):
                artifacts = observations[0]["artifacts"]
                if not (len(artifacts) == 1 and artifacts[0]["path"] == "solution.sh"
                        and artifacts[0]["role"] == "script"):
                    self.assertFalse(row["passed"])
                    continue
                source = artifacts[0]["text"].encode()
                self.assertEqual(artifacts[0]["bytes"], len(source))
                self.assertEqual(artifacts[0]["sha256"], hashlib.sha256(source).hexdigest())
                generated = matches(observations[0], samples[0])
                checks = [matches(r, s) for r, s in zip(observations[1:], samples, strict=True)]
                assertions += sum(checks)
                scripts += generated and all(checks)
            else:
                checks = [matches(r, s) for r, s in zip(observations, samples, strict=True)]
                executed += all(map(completed, observations))
                accurate += all(checks)
            self.assertEqual(row["checks"], checks)

        counts = [executed, accurate, assertions, scripts]
        totals = [20, 20, 24, 8]
        minima = [95, 95, 85, 85]
        keys = ["commandExecution", "commandAccuracy", "scriptAssertions", "scriptCases"]
        self.assertEqual(counts, [gate[k] for k in keys])
        self.assertEqual(summary["metrics"], list(map(list, zip(counts, totals, minima))))
        self.assertTrue(summary["passed"])
        self.assertTrue(all(100 * hit >= base * pct for hit, base, pct in zip(counts, totals, minima)))


if __name__ == "__main__":
    unittest.main()
