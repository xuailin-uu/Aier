import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Thread
from unittest import TestCase, skipUnless
from unittest.mock import Mock

from context_recovery import CONTEXT_EXHAUSTED, ResumePoint, context_recovery
from events import Journal
from recovery import Recovery
from run import TaskFailure, run_agent


class ContextRecoveryTests(TestCase):
    def test_unknown_write_stops_before_creating_resume_candidate(self):
        with TemporaryDirectory() as tmp, Recovery.open(Path(tmp), "A00", "unknown") as ledger:
            ledger.admit_tool("1:write", {"command": "write once"}, fixed=False)
            invoke = Mock(side_effect=TaskFailure(CONTEXT_EXHAUSTED, "context"))
            point = Mock()
            with self.assertRaises(TaskFailure) as error:
                context_recovery(invoke, point, ledger, "test", 24576, lambda: 25, Mock(), enabled=True)
            self.assertEqual(error.exception.code, "RECOVERY_OPERATION_UNCERTAIN")
            invoke.assert_called_once()
            point.assert_not_called()

    def test_nonprogress_and_other_provider_errors_are_terminal(self):
        with TemporaryDirectory() as tmp, Recovery.open(Path(tmp), "A00", "repeat") as ledger:
            preserved = Mock()
            point = Mock(return_value=ResumePoint("same", "archive", (), preserved))
            invoke = Mock(side_effect=TaskFailure(CONTEXT_EXHAUSTED, "context"))
            with self.assertRaises(TaskFailure) as error:
                context_recovery(invoke, point, ledger, "test", 24576, lambda: 25, Mock(), enabled=True)
            self.assertEqual(error.exception.code, "CONTEXT_RECOVERY_NO_PROGRESS")
            self.assertEqual(invoke.call_count, 2)
            self.assertEqual(len(ledger.state["contextRecoveries"]), 1)
            preserved.assert_called_once()
            self.assertLess(ledger.state["contextRecoveries"][0]["contextWindow"], 24576)
            point.reset_mock()
            with self.assertRaises(TaskFailure) as error:
                context_recovery(Mock(side_effect=TaskFailure("ai.authentication_failed", "auth")),
                                 point, ledger, "test", 24576, lambda: 25, Mock(), enabled=True)
            self.assertEqual(error.exception.code, "ai.authentication_failed")
            point.assert_not_called()

    @skipUnless(os.environ.get("FULLSTACK_P1_RUNTIME"), "requires the built WSL runtime")
    def test_real_sidecar_overflow_after_write_resumes_same_task_without_replaying_write(self):
        runtime = Path(os.environ["FULLSTACK_P1_RUNTIME"])
        with TemporaryDirectory() as directory, Recovery.open(Path(directory), "B00", "context") as ledger:
            root = Path(directory)
            side_effect = root / "journal"
            observed = []

            class Provider(BaseHTTPRequestHandler):
                def do_POST(self):
                    payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                    observed.append(payload)
                    if len(observed) == 2:
                        data = json.dumps({"error": {"type": "invalid_request_error",
                                           "code": "context_length_exceeded", "message": "context test"}}).encode()
                        self.send_response(400)
                        self.send_header("Content-Type", "application/json")
                        self.end_headers()
                        self.wfile.write(data)
                        return
                    if len(observed) == 1:
                        tool = {"index": 0, "id": "single-write", "type": "function",
                                "function": {"name": "execute", "arguments": '{"command":"append record"}'}}
                        delta = {"role": "assistant", "tool_calls": [tool]}
                        finish = "tool_calls"
                    else:
                        delta = {"role": "assistant", "content": "confirmed existing write"}
                        finish = "stop"
                    chunks = [(delta, None, None), ({}, finish, {"prompt_tokens": 12,
                               "completion_tokens": 3, "total_tokens": 15})]
                    rows = [{"id": "fixture", "object": "chat.completion.chunk", "model": "fixture", "created": 1,
                             "choices": [{"index": 0, "delta": content, "finish_reason": reason}], "usage": usage}
                            for content, reason, usage in chunks]
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream")
                    self.end_headers()
                    self.wfile.write(("".join("data: " + json.dumps(row) + "\n\n" for row in rows)
                                      + "data: [DONE]\n\n").encode())

                def log_message(self, format, *args):
                    pass

            def shell(command, timeout):
                self.assertEqual(command, "append record")
                with side_effect.open("a") as file:
                    file.write("one\n")
                return 0, b"written once"

            owned = Mock()
            owned.shell.side_effect = shell
            with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
                thread = Thread(target=server.serve_forever)
                thread.start()
                try:
                    config = {"MODEL": "fixture", "OPENAI_API_KEY": "fixture",
                              "OPENAI_BASE_URL": f"http://127.0.0.1:{server.server_port}/v1"}
                    def invoke(prompt, window, available):
                        return run_agent(runtime, config, prompt, owned, Journal(root), "B00",
                                         timeout=available, recovery=ledger, development=True, context_window=window)
                    result = context_recovery(invoke, lambda: ResumePoint("source", "checkpoint", ("journal",)),
                                              ledger, "append one record", 24576,
                                              lambda: ledger.start_runtime(30), Mock(), enabled=True)
                finally:
                    server.shutdown()
                    thread.join(5)
            self.assertEqual(result["requests"], 1)
            self.assertEqual(side_effect.read_text(), "one\n")
            self.assertEqual(ledger.budget()["toolDispatches"], 1)
            self.assertEqual(ledger.budget()["inputTokens"], 24)
            self.assertEqual(len(observed), 3)
            self.assertIn("当前源码清单", str(observed[-1]["messages"]))
