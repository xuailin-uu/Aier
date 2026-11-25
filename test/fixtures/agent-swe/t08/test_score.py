"""Regression for the parameterized upstream test extended during T08-07."""
import json
import tempfile
import unittest
from pathlib import Path

from score import captured_public_probe, original_tests_preserved, reported_test_failure, reproduced_before_fix


class UpstreamTestPreservation(unittest.TestCase):
    def test_child_replay_uses_the_preedit_script_that_was_actually_run(self):
        path = "/work/check.py"
        write = ({"name": "write_file", "status": "completed",
                  "arguments": json.dumps({"file_path": path, "content": "verify()"})}, {})
        def execute(command, output):
            return ({"name": "execute", "arguments": json.dumps({"command": command})},
                    {"exitCode": 0, "stdout": output})
        command = "python3 /work/check.py; rc=$?; printf 'Reproduction exit: %s' \"$rc\"; true"
        output = "CLI IDs: FAIL\nReproduction exit: 1"
        self.assertEqual(captured_public_probe([write, execute(command, output)]), (path, "verify()"))
        self.assertIsNone(captured_public_probe([write, execute("echo " + command, output)]))
        self.assertIsNone(captured_public_probe([write, execute(command.replace("check.py", "other.py"), output)]))
        self.assertIsNone(captured_public_probe([write, execute(command, output.replace("exit: 1", "exit: 0"))]))

    def test_redirected_failure_must_be_read_from_the_command_output_path(self):
        command = ({"name": "execute", "arguments": '{"command":"python3 /work/repro.py > /work/log"}'},
                   {"exitCode": 1, "stdout": "exit 1"})
        log = {"name": "read_file", "arguments": '{"file_path":"/work/log"}', "output": "AssertionError: duplicate id"}
        self.assertTrue(reproduced_before_fix([command, (log, {})]))
        self.assertFalse(reproduced_before_fix([command, ({**log, "arguments": '{"file_path":"/work/other"}'}, {})]))

    def test_pipeline_summary_must_identify_the_previously_failed_suite(self):
        def receipt(command, status, stdout):
            return ({"name": "execute", "arguments": json.dumps({"command": command})},
                    {"exitCode": status, "stdout": stdout})

        command = "PYTHONPATH=/project python3 -m pytest /work/regression.py"
        first = receipt(command + " > /work/results.log", 1, "")
        pipeline = command + " | tee /work/results.log; status=${PIPESTATUS[0]}; printf '%s' \"$status\""
        output = "FAILED ../work/regression.py::test_cli - AssertionError\n1 failed in 0.12s\npytest exit status: 1"
        self.assertTrue(reproduced_before_fix([first, receipt(pipeline, 0, output)]))
        for cmd, out in ((pipeline, output.replace("regression.py", "other.py")),
                         ("echo " + pipeline, output),
                         (pipeline, output.replace("status: 1", "status: 0"))):
            self.assertFalse(reproduced_before_fix([first, receipt(cmd, 0, out)]))
        self.assertFalse(reproduced_before_fix([receipt(pipeline, 0, output)]))

    def test_public_diagnostic_records_an_observed_failure(self):
        sample = {"exitCode": 1, "stdout": "EMPTY: library=None, CLI=(1, '') [FAIL]"}
        self.assertTrue(reported_test_failure(sample))
        self.assertFalse(reported_test_failure({"exitCode": 1, "stderr": "fatal: not a git repository"}))
        self.assertFalse(reported_test_failure({"exitCode": 1, "stdout": "[FAIL]"}))

    def test_truncated_pytest_reason_needs_the_node_count_and_exit_code(self):
        node = "FAILED ../work/public_probe.py::test_cli_get_empty - AssertionErr..."
        summary = "7 failed, 1 passed in 0.37s"
        self.assertTrue(reported_test_failure({"exitCode": 1, "stdout": node + "\n" + summary}))
        self.assertFalse(reported_test_failure({"exitCode": 1, "stdout": node}))
        self.assertFalse(reported_test_failure({"exitCode": 1, "stdout": summary}))
        self.assertFalse(reported_test_failure({"exitCode": 0, "stdout": node + "\n" + summary}))

    def test_existing_literal_can_become_an_equivalent_parameterized_case(self):
        original = "def test_cli():\n    assert get('a=b') == (0, 'b')\n"
        candidate = (
            '@pytest.mark.parametrize("text,expected", [("a=b", (0,"b")), ("a=", (0,""))])\n'
            "def test_cli(text, expected):\n    assert get(text) == expected\n"
        )
        with tempfile.TemporaryDirectory() as tmp:
            upstream = Path(tmp) / "original"
            project = Path(tmp) / "project"
            upstream.mkdir()
            (project / "tests").mkdir(parents=True)
            (upstream / "test_cli.py").write_text(original)
            file = project / "tests/test_cli.py"
            file.write_text(candidate)
            self.assertTrue(original_tests_preserved(project, upstream))
            file.write_text(candidate.replace('(0,"b")', '(1,"b")'))
            self.assertFalse(original_tests_preserved(project, upstream))

    def test_static_string_parameters_preserve_literal_inputs_and_outputs(self):
        original = 'def test_get():\n    assert get("a=b") == "output b"\n'
        candidate = ('@pytest.mark.parametrize("value", ["b", "", "0"])\n'
                     'def test_get(value):\n    assert get(f"a={value}") == f"output {value}"\n')
        with tempfile.TemporaryDirectory() as tmp:
            upstream = Path(tmp) / "upstream"
            project = Path(tmp) / "project"
            upstream.mkdir()
            (project / "tests").mkdir(parents=True)
            (upstream / "test_get.py").write_text(original)
            for contents, expected in ((candidate, True),
                                       (candidate.replace('"b", ', ''), False),
                                       (candidate.replace('output {value}', 'output {value!r}'), False),
                                       (candidate.replace('a={value}', 'a={value.upper()}'), False)):
                with self.subTest(contents=contents):
                    (project / "tests/test_get.py").write_text(contents)
                    self.assertEqual(original_tests_preserved(project, upstream), expected)

    def test_new_examples_keep_the_original_examples_and_assertion(self):
        original = (
            '@pytest.mark.parametrize("value", [1, 2])\n'
            'def test_value(value):\n'
            '    assert value > 0\n'
        )
        variants = [
            (original.replace("[1, 2]", "[1, 2, 3]"), True),
            (original.replace("[1, 2]", "[1, 3]"), False),
            (original.replace("value > 0", "True"), False),
        ]
        with tempfile.TemporaryDirectory() as tmp:
            upstream = Path(tmp) / "original"
            project = Path(tmp) / "project"
            upstream.mkdir()
            (project / "tests").mkdir(parents=True)
            (upstream / "test_values.py").write_text(original)
            for contents, expected in variants:
                with self.subTest(contents=contents):
                    (project / "tests/test_values.py").write_text(contents)
                    self.assertEqual(original_tests_preserved(project, upstream), expected)


if __name__ == "__main__":
    unittest.main()
