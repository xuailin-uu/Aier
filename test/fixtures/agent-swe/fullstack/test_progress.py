import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from events import Journal, read_model_config
from serve import Snapshot


class ProgressTests(TestCase):
    def test_model_environment_is_parsed_as_data_and_only_named_keys_are_selected(self):
        with TemporaryDirectory() as folder:
            path = Path(folder) / ".env"
            path.write_text(
                "\ufeffOPENAI_API_KEY='test-api-secret'\nexport MODEL=sample\n"
                "OPENAI_BASE_URL=https://example.invalid/v1\nEXTERNAL_DB_PASSWORD=demo-sensitive-placeholder\n"
                "EXTERNAL_DB_USER=postgres\n",
                encoding="utf-8",
            )
            config, secrets = read_model_config(path)
        self.assertEqual(set(config), {"MODEL", "OPENAI_BASE_URL", "OPENAI_API_KEY"})
        self.assertIn("demo-sensitive-placeholder", secrets)
        self.assertNotIn("postgres", secrets)

    def test_errors_remain_queryable_across_recovery_and_secrets_never_reach_snapshot(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            journal = Journal(root, ["only-in-host-fixture"], "attempt-one")
            journal.emit("A00", "构建", "error", "构建失败", code="EXIT_1",
                         detail="\x1b[31monly-in-host-fixture\x1b[0m")
            journal.emit("A00", "构建", "recovered", "重新运行通过")
            journal.emit("A00", "初验", "passed", "初验通过", kind="pilot")
            snapshot = Snapshot(root).snapshot()
            self.assertEqual((snapshot["failures"], snapshot["recovered"]), (1, 1))
            self.assertEqual(snapshot["cases"][0]["kind"], "pilot")
            self.assertEqual(snapshot["faults"][1]["code"], "EXIT_1")
            self.assertNotIn("only-in-host-fixture", json.dumps(snapshot))

    def test_retries_sum_usage_even_if_model_step_numbers_repeat(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            for attempt, input_tokens in [("first", 10), ("second", 22)]:
                journal = Journal(root, attempt=attempt)
                journal.emit("CAL", "模型", "info", "用量", kind="usage", step=1, input=input_tokens, output=4)
                journal.emit("CAL", "模型", "info", "同一调用重发事件", kind="usage", step=1, input=input_tokens, output=4)
            self.assertEqual(Snapshot(root).snapshot()["tokens"], {"input": 32, "output": 8})

    def test_newline_boundary_ignores_incomplete_append(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            journal = Journal(root)
            journal.emit("CAL", "模型", "error", "可读事件")
            with journal.path.open("ab") as log:
                log.write(b'{"unwritten":')
            self.assertEqual(Snapshot(root).snapshot()["failures"], 1)

    def test_malformed_complete_event_is_reported(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "events.jsonl").write_bytes(b'{"broken":\n')
            with self.assertRaises(ValueError):
                Snapshot(root).snapshot()
