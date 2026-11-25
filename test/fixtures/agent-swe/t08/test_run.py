"""Evidence that can pause dispatch while the configured development model is offline."""
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from run import failed_before_first_tool, wait_for_transport


class TransportFailure(unittest.TestCase):
    def test_transport_recovery_is_bounded_and_does_not_send_credentials(self):
        with tempfile.TemporaryDirectory() as directory:
            config = Path(directory) / "isolated.env"
            config.write_text("OPENAI_BASE_URL=https://example.invalid/v1\nOPENAI_API_KEY=fixture-secret\n")
            for codes in ([1, 1, 0], [1] * 5):
                with self.subTest(codes=codes), patch("run.windows", return_value="probe.mjs"), \
                     patch("run.time.sleep") as sleep, patch("builtins.print"), \
                     patch("run.subprocess.run", side_effect=[SimpleNamespace(returncode=n) for n in codes]) as run:
                    if codes[-1]:
                        with self.assertRaisesRegex(SystemExit, "not started"):
                            wait_for_transport(Path("node.exe"), config, "T08-01")
                    else:
                        wait_for_transport(Path("node.exe"), config, "T08-01")
                    self.assertEqual(run.call_count, len(codes))
                    self.assertEqual(sleep.call_count, len(codes) - 1)
                    self.assertTrue(all(call.kwargs["input"] == "https://example.invalid/v1"
                                        for call in run.call_args_list))

    def test_only_a_transport_failure_before_all_tool_work_counts(self):
        with tempfile.TemporaryDirectory() as directory:
            case = Path(directory)
            self.assertFalse(failed_before_first_tool(case))
            for status, failure, tools, expected in (
                ("failed", "ai.network_failed", [], True),
                ("failed", "ai.provider_unavailable", [], True),
                ("failed", "ai.provider_unavailable", [{"name": "edit_file"}], False),
                ("failed", "ai.agent_tool_arguments_invalid", [], False),
                ("completed", None, [], False),
            ):
                with self.subTest(status=status, failure=failure, tools=tools):
                    end = {"message": {"status": status, "toolCalls": tools}, "failureCode": failure}
                    (case / "generation.jsonl").write_text("{}\n" + json.dumps(end) + "\n")
                    self.assertEqual(failed_before_first_tool(case), expected)
