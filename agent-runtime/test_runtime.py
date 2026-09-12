import asyncio
import unittest
from datetime import datetime, timezone
from types import SimpleNamespace
from unittest.mock import patch

from langchain_core.language_models.fake_chat_models import FakeMessagesListChatModel
from langchain_core.messages import AIMessage, HumanMessage, ToolMessage
from pydantic import Field, ValidationError

from runtime import (AgentFailure, DateTimeInput, RegisteredToolsMiddleware,
                     RunControl, StdinProtocol, create_model, current_datetime,
                     default_registry, diagnostic, failure_code, run, MAX_TOOL_RESULT_BYTES, TOOL_RESULT_RETRY)


class ToolModel(FakeMessagesListChatModel):
    exposed_tools: list[str] = Field(default_factory=list)

    def bind_tools(self, tools, **kwargs):
        self.exposed_tools.extend(tool.name for tool in tools)
        return self


class RuntimeTests(unittest.IsolatedAsyncioTestCase):
    async def test_diagnostics_keep_http_status_without_exception_content(self):
        events = []
        async def emit(event): events.append(event)
        error = ValueError("SECRET provider body Authorization: Bearer SECRET")
        error.status_code = 429
        await diagnostic(emit, "model", "failed", 2, error=error)
        self.assertEqual(events[0]["error_code"], "ai.rate_limited")
        self.assertEqual(events[0]["http_status"], 429)
        self.assertEqual(events[0]["exception_kind"], "ValueError")
        self.assertNotIn("SECRET", str(events))

    async def test_diagnostics_reject_arbitrary_exception_names_and_status(self):
        events = []
        async def emit(event): events.append(event)
        error = type("SECRET", (Exception,), {"status_code": "SECRET"})("SECRET")
        await diagnostic(emit, "runtime", "failed", error=error)
        self.assertEqual(events[0]["exception_kind"], "unknown")
        self.assertIsNone(events[0]["http_status"])
        self.assertNotIn("SECRET", str(events))

    async def test_model_failure_has_step_diagnostics_and_preserves_exception(self):
        events = []
        async def emit(event): events.append(event)
        policy = RegisteredToolsMiddleware(default_registry(), RunControl(emit), emit, 128000, 1024)
        request = SimpleNamespace(messages=[HumanMessage(content="SECRET")], override=lambda **kwargs: kwargs)
        async def handler(request): raise TimeoutError("SECRET")
        with self.assertRaises(TimeoutError):
            await policy.awrap_model_call(request, handler)
        self.assertEqual([e["outcome"] for e in events], ["started", "failed"])
        self.assertEqual(events[-1]["step"], 1)
        self.assertEqual(events[-1]["error_code"], "ai.agent_timeout")
        self.assertGreaterEqual(events[-1]["elapsed_ms"], 0)
        self.assertNotIn("SECRET", str(events))

    async def test_anthropic_gateway_uses_exact_configured_endpoint_and_both_auth_headers(self):
        import httpx2 as httpx
        requests = []
        async def respond(request):
            requests.append(request)
            chunks = [
                ("message_start", {"type": "message_start", "message": {"id": "test", "type": "message", "role": "assistant", "content": [], "model": "claude-test", "usage": {"input_tokens": 10, "output_tokens": 0}, "stop_reason": None}}),
                ("content_block_start", {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                ("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hello"}}),
                ("content_block_stop", {"type": "content_block_stop", "index": 0}),
                ("message_delta", {"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": None}, "usage": {"output_tokens": 1}}),
                ("message_stop", {"type": "message_stop"}),
            ]
            import json
            body = "".join(f"event: {kind}\ndata: {json.dumps(data)}\n\n" for kind, data in chunks)
            return httpx.Response(200, headers={"content-type": "text/event-stream"}, content=body)
        original = httpx.AsyncClient
        class MockClient(original):
            def __init__(self, **kwargs):
                super().__init__(**kwargs, transport=httpx.MockTransport(respond))
        config = {"model": "claude-test", "apiKey": "test-only", "baseUrl": "https://example.invalid/anthropic",
                  "format": "anthropicMessages", "contextLimit": 16000, "parameters": {"max_tokens": 512}}
        with patch("httpx2.AsyncClient", MockClient):
            model, _ = create_model(config)
            pieces = [chunk async for chunk in model.astream([HumanMessage(content="hello")])]
            self.assertEqual("".join(chunk.text for chunk in pieces), "Hello")
            self.assertEqual(str(requests[0].url), "https://example.invalid/anthropic/messages")
            self.assertEqual(requests[0].headers["authorization"], "Bearer test-only")
            self.assertEqual(requests[0].headers["x-api-key"], "test-only")
            self.assertFalse(model._async_client._client.follow_redirects)
            await model._async_client.close()

    async def test_timeout_while_paused_never_completes_response(self):
        events = []
        async def emit(event): events.append(event)
        control = RunControl(emit)
        control.set_paused(True)
        with self.assertRaises(TimeoutError):
            await asyncio.wait_for(run({"messages": [{"role": "user", "content": "hello"}]},
                emit, control, model=ToolModel(responses=[AIMessage(content="unused")])), timeout=0.05)
        self.assertFalse(any(e["type"] == "done" for e in events))

    async def test_truncated_response_keeps_partial_text_but_is_not_completed(self):
        events = []
        async def emit(event): events.append(event)
        model = ToolModel(responses=[AIMessage(content="partial", response_metadata={"finish_reason": "length"})])
        with self.assertRaises(AgentFailure) as error:
            await run({"messages": [{"role": "user", "content": "hello"}]}, emit, RunControl(emit), model=model)
        self.assertEqual(error.exception.code, "ai.agent_incomplete_response")
        self.assertTrue(any(e["type"] == "delta" for e in events))
        self.assertFalse(any(e["type"] == "done" for e in events))

    async def test_tool_execution_is_serial_even_when_model_selects_multiple(self):
        async def emit(event): pass
        policy = RegisteredToolsMiddleware(default_registry(), RunControl(emit), emit, 8192, 1024)
        active, peak = 0, 0
        async def handler(request):
            nonlocal active, peak
            active += 1
            peak = max(peak, active)
            await asyncio.sleep(0)
            active -= 1
            return ToolMessage(content="ok", tool_call_id=request.tool_call["id"])
        await asyncio.gather(*(policy.awrap_tool_call(SimpleNamespace(tool_call={
            "id": str(i), "name": "current_datetime", "args": {}}), handler) for i in range(3)))
        self.assertEqual(peak, 1)

    async def test_provider_errors_are_classified_without_exposing_details(self):
        class ProviderError(Exception):
            status_code = 401
        error = ProviderError("secret response body")
        self.assertEqual(failure_code(error), "ai.authentication_failed")
        error.status_code = 429
        self.assertEqual(failure_code(error), "ai.rate_limited")
        self.assertEqual(failure_code(TimeoutError("secret")), "ai.agent_timeout")

    async def test_stdin_preserves_coalesced_control_frames_and_bounds_input(self):
        reader = StdinProtocol()
        with patch("runtime.os.read", return_value=b'{"start":true}\n{"paused":true}\n'):
            self.assertEqual(reader.readline(128), b'{"start":true}\n')
            self.assertEqual(reader.readline(128), b'{"paused":true}\n')
        with patch("runtime.os.read", return_value=b'x' * 32):
            with self.assertRaises(ValueError): reader.readline(32)

    async def test_datetime_returns_real_timezone_aware_result(self):
        result = await current_datetime("UTC")
        actual = datetime.fromisoformat(result["iso8601"])
        self.assertLess(abs((datetime.now(timezone.utc) - actual).total_seconds()), 3)
        self.assertEqual(result["timezone"], "UTC")
        self.assertAlmostEqual(result["unixSeconds"], actual.timestamp(), delta=1)

    async def test_timezone_validation_and_registry_duplicates(self):
        self.assertEqual((await current_datetime("not/a/timezone"))["error"], "invalid_timezone")
        with self.assertRaises(ValidationError):
            DateTimeInput(timezone="UTC", shell="whoami")
        registry = default_registry()
        with self.assertRaises(ValueError):
            registry.register(registry.tools()[0])

    async def test_deep_agent_tool_selection_result_and_stream(self):
        model = ToolModel(responses=[
            AIMessage(content="", tool_calls=[{
                "id": "date-1", "name": "current_datetime", "args": {"timezone": "UTC"}}]),
            AIMessage(content="The time was retrieved."),
        ])
        events = []
        async def emit(event): events.append(event)
        await run({"messages": [{"role": "user", "content": "What time is it?"}]},
                  emit, RunControl(emit), model=model)
        tools = [event["call"] for event in events if event["type"] == "tool"]
        self.assertEqual([call["status"] for call in tools], ["running", "completed"])
        self.assertIn("iso8601", tools[-1]["output"])
        self.assertEqual(set(model.exposed_tools), {"current_datetime"})
        self.assertTrue(any(event["type"] == "delta" for event in events))
        self.assertEqual(events[-1]["type"], "done")

    async def test_pause_resume_keeps_same_run_and_does_not_replay(self):
        events, paused = [], asyncio.Event()
        async def emit(event):
            events.append(event)
            if event == {"type": "state", "paused": True}: paused.set()
        control = RunControl(emit)
        control.set_paused(True)
        model = ToolModel(responses=[AIMessage(content="resumed")])
        task = asyncio.create_task(run({"messages": [{"role": "user", "content": "hello"}]},
                                       emit, control, model=model))
        await asyncio.wait_for(paused.wait(), 2)
        self.assertFalse(task.done())
        self.assertFalse(model.exposed_tools)
        control.set_paused(False)
        await asyncio.wait_for(task, 2)
        self.assertEqual([e["paused"] for e in events if e["type"] == "state"], [True, False])
        self.assertEqual(sum(e["type"] == "done" for e in events), 1)

    async def test_cancel_while_paused_finishes_without_completion(self):
        events, paused = [], asyncio.Event()
        async def emit(event):
            events.append(event)
            if event.get("paused"): paused.set()
        control = RunControl(emit)
        control.set_paused(True)
        task = asyncio.create_task(run({"messages": [{"role": "user", "content": "hello"}]},
                                       emit, control, model=ToolModel(responses=[AIMessage(content="unused")])))
        await asyncio.wait_for(paused.wait(), 2)
        task.cancel()
        with self.assertRaises(asyncio.CancelledError): await task
        self.assertFalse(any(e["type"] == "done" for e in events))

    async def test_unregistered_tool_is_rejected_before_execution(self):
        async def emit(event): pass
        policy = RegisteredToolsMiddleware(default_registry(), RunControl(emit), emit, 8192, 1024)
        called = False
        async def handler(request):
            nonlocal called
            called = True
        with self.assertRaises(AgentFailure) as error:
            await policy.awrap_tool_call(SimpleNamespace(tool_call={"id": "x", "name": "execute", "args": {}}), handler)
        self.assertEqual(error.exception.code, "ai.agent_tool_not_allowed")
        self.assertFalse(called)

    async def test_tool_failure_is_returned_to_model_without_exception_text(self):
        events = []
        async def emit(event): events.append(event)
        policy = RegisteredToolsMiddleware(default_registry(), RunControl(emit), emit, 8192, 1024)
        async def handler(request): raise RuntimeError("SECRET-DO-NOT-EXPOSE")
        result = await policy.awrap_tool_call(SimpleNamespace(tool_call={
            "id": "x", "name": "current_datetime", "args": {}}), handler)
        self.assertIsInstance(result, ToolMessage)
        self.assertEqual(result.status, "error")
        self.assertNotIn("SECRET", str(events))

    async def test_invalid_tool_result_emits_failure_before_stopping_agent(self):
        events = []
        async def emit(event): events.append(event)
        policy = RegisteredToolsMiddleware(default_registry(), RunControl(emit), emit, 8192, 1024)
        async def handler(request): return "not a tool message"
        with self.assertRaises(AgentFailure) as error:
            await policy.awrap_tool_call(SimpleNamespace(tool_call={
                "id": "x", "name": "current_datetime", "args": {}}), handler)
        self.assertEqual(error.exception.code, "ai.agent_tool_result_invalid")
        calls = [event["call"] for event in events if event["type"] == "tool"]
        self.assertEqual([call["status"] for call in calls], ["running", "failed"])
        self.assertEqual(calls[-1]["output"], "工具执行失败")

    async def test_context_trims_whole_old_turns_and_rejects_large_current_turn(self):
        async def emit(event): pass
        policy = RegisteredToolsMiddleware(default_registry(), RunControl(emit), emit, 4096, 1024)
        seen = []
        async def handler(request): seen.extend(request.messages)
        current = HumanMessage(content="keep me")
        request = SimpleNamespace(messages=[HumanMessage(content="old" * 2000), AIMessage(content="old answer"), current],
                                  override=lambda **kwargs: SimpleNamespace(**kwargs))
        await policy.awrap_model_call(request, handler)
        self.assertEqual(seen, [current])
        request.messages = [HumanMessage(content="large" * 2000)]
        with self.assertRaises(AgentFailure) as error:
            await policy.awrap_model_call(request, handler)
        self.assertEqual(error.exception.code, "ai.context_length_exceeded")

    async def test_context_oversized_tool_result_returns_retry_feedback_with_call_id(self):
        async def emit(event): pass
        policy = RegisteredToolsMiddleware(default_registry(), RunControl(emit), emit, 4096, 1024)
        original = ToolMessage(content="x" * 20000, tool_call_id="large")
        messages = [HumanMessage(content="query"),
                    AIMessage(content="", tool_calls=[{"id": "large", "name": "current_datetime", "args": {}}]),
                    original]
        seen = []
        async def handler(request): seen.extend(request.messages)
        await policy.awrap_model_call(SimpleNamespace(messages=messages,
            override=lambda **kwargs: SimpleNamespace(**kwargs)), handler)
        self.assertEqual(seen[-1].content, TOOL_RESULT_RETRY)
        self.assertEqual(seen[-1].tool_call_id, "large")
        self.assertEqual(seen[-1].status, "error")
        self.assertEqual(original.content, "x" * 20000)

    async def test_tool_result_size_boundary_and_recoverable_overflow(self):
        events = []
        async def emit(event): events.append(event)
        policy = RegisteredToolsMiddleware(default_registry(), RunControl(emit), emit, 128000, 1024)
        request = SimpleNamespace(tool_call={"id": "large", "name": "current_datetime", "args": {}})
        for size in (16 * 1024 + 1, MAX_TOOL_RESULT_BYTES, MAX_TOOL_RESULT_BYTES + 1):
            async def handler(request):
                return ToolMessage(content="x" * size, tool_call_id="large")
            result = await policy.awrap_tool_call(request, handler)
            if size <= MAX_TOOL_RESULT_BYTES:
                self.assertEqual(result.status, "success")
                self.assertEqual(len(events[-1]["call"]["output"]), size)
            else:
                self.assertEqual(result.status, "error")
                self.assertIn("ai.agent_tool_result_too_large", result.content)
                self.assertEqual(events[-1]["call"]["status"], "failed")

    async def test_corrective_retries_remain_within_tool_call_budget(self):
        async def emit(event): pass
        policy = RegisteredToolsMiddleware(default_registry(), RunControl(emit), emit, 8192, 1024)
        policy.calls = 32
        called = False
        async def handler(request):
            nonlocal called
            called = True
        with self.assertRaises(AgentFailure) as error:
            await policy.awrap_tool_call(SimpleNamespace(tool_call={
                "id": "retry", "name": "current_datetime", "args": {}}), handler)
        self.assertEqual(error.exception.code, "ai.agent_tool_limit")
        self.assertFalse(called)

    async def test_model_and_parameter_switching_preserves_protocol(self):
        config = {"model": "first", "apiKey": "test-only", "baseUrl": "http://127.0.0.1:1/v1",
                  "format": "chatCompletions", "contextLimit": 16000,
                  "parameters": {"max_tokens": 512, "temperature": 0.2, "top_p": 0.8, "enable_thinking": False}}
        first, budget = create_model(config)
        self.assertEqual(first.model_name, "first")
        self.assertEqual(first.temperature, 0.2)
        self.assertEqual(first.extra_body, {"enable_thinking": False})
        self.assertEqual(budget, 512)
        config.update(model="second", format="responses")
        config["parameters"] = {"max_output_tokens": 1024, "temperature": 0.7}
        second, budget = create_model(config)
        self.assertEqual(second.model_name, "second")
        self.assertTrue(second.use_responses_api)
        self.assertEqual(second.temperature, 0.7)
        self.assertEqual(budget, 1024)
        await first.root_async_client.close()
        await second.root_async_client.close()


if __name__ == "__main__":
    unittest.main()
