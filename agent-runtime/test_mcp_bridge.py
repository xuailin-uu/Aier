import asyncio
import json
import unittest

from langchain_core.messages import AIMessage

from runtime import (AgentFailure, McpToolBridge, RunControl, default_registry, run,
                     MAX_TOOL_RESULT_BYTES, MAX_PROTOCOL_FRAME_BYTES, StdinProtocol)
from test_runtime import ToolModel


def definition(name):
    return {"name": name, "description": "Isolated MCP verification tool",
            "inputSchema": {"type": "object", "properties": {"value": {"type": "integer"}},
                            "required": ["value"], "additionalProperties": False}}


class McpBridgeTests(unittest.IsolatedAsyncioTestCase):
    async def test_real_agent_graph_exposes_multiple_mcp_tools_and_consumes_broker_results(self):
        events = []
        names = ["mcp__fixture_a__probe", "mcp__fixture_b__probe"]
        async def emit(event):
            events.append(event)
            if event["type"] == "mcpRequest":
                self.assertIn(event["name"], names)
                self.assertEqual(event["arguments"], {"value": 21})
                self.assertTrue(bridge.deliver({"id": event["id"], "output": '{"value":42}', "isError": False}))
        bridge = McpToolBridge(emit)
        model = ToolModel(responses=[
            AIMessage(content="", tool_calls=[{"id": "call-a", "name": names[0], "args": {"value": 21}},
                                               {"id": "call-b", "name": names[1], "args": {"value": 21}}]),
            AIMessage(content="Both MCP tools returned 42."),
        ])
        await run({"messages": [{"role": "user", "content": "Check both tools"}],
                   "mcpTools": [definition(name) for name in names]}, emit, RunControl(emit),
                  model=model, mcp_bridge=bridge)
        self.assertEqual(set(model.exposed_tools), {*names, "current_datetime"})
        completed = [event["call"] for event in events if event["type"] == "tool" and event["call"]["status"] == "completed"]
        self.assertEqual([call["name"] for call in completed], names)
        self.assertTrue(all(json.loads(call["output"])["value"] == 42 for call in completed))
        self.assertEqual(events[-1]["type"], "done")
        self.assertIsNone(bridge.pending)

    async def test_mcp_is_error_marks_tool_failed_instead_of_success(self):
        events = []
        name = "mcp__fixture__probe"
        async def emit(event):
            events.append(event)
            if event["type"] == "mcpRequest":
                bridge.deliver({"id": event["id"], "output": "mcp_plugin.disabled: MCP 服务已关闭", "isError": True})
        bridge = McpToolBridge(emit)
        model = ToolModel(responses=[AIMessage(content="", tool_calls=[{"id": "call", "name": name, "args": {"value": 1}}]),
                                     AIMessage(content="The service is disabled.")])
        await run({"messages": [{"role": "user", "content": "Check"}], "mcpTools": [definition(name)]},
                  emit, RunControl(emit), model=model, mcp_bridge=bridge)
        statuses = [event["call"]["status"] for event in events if event["type"] == "tool"]
        self.assertEqual(statuses, ["running", "failed"])

    async def test_cancel_discards_pending_request_and_rejects_late_or_mismatched_reply(self):
        requests = []
        async def emit(event): requests.append(event)
        bridge = McpToolBridge(emit)
        task = asyncio.create_task(bridge.call("mcp__fixture__probe", {"value": 1}))
        await asyncio.sleep(0)
        self.assertFalse(bridge.deliver({"id": "other-request", "output": "wrong", "isError": False}))
        task.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await task
        self.assertIsNone(bridge.pending)
        self.assertFalse(bridge.deliver({"id": requests[0]["id"], "output": "late", "isError": False}))

    async def test_large_result_crosses_bridge_and_escaped_control_frame(self):
        events = []
        output = "\x01" * MAX_TOOL_RESULT_BYTES
        async def emit(event): events.append(event)
        bridge = McpToolBridge(emit)
        task = asyncio.create_task(bridge.call("mcp__fixture__probe", {"value": 1}))
        await asyncio.sleep(0)
        result = {"id": events[0]["id"], "output": output, "isError": False}
        self.assertFalse(bridge.deliver({**result, "output": output + "x"}))
        payload = json.dumps({"mcpResult": result}).encode() + b"\n"
        self.assertLess(len(payload), MAX_PROTOCOL_FRAME_BYTES)
        reader = StdinProtocol()
        reader.pending.extend(payload)
        decoded = json.loads(reader.readline(MAX_PROTOCOL_FRAME_BYTES))["mcpResult"]
        self.assertTrue(bridge.deliver(decoded))
        self.assertEqual(await task, output)
        self.assertIsNone(bridge.pending)

    async def test_oversize_error_allows_corrected_tool_call_and_task_completion(self):
        events, requests = [], []
        name = "mcp__fixture__probe"
        async def emit(event):
            events.append(event)
            if event["type"] == "mcpRequest":
                requests.append(event["arguments"])
                failed = len(requests) == 1
                bridge.deliver({"id": event["id"], "isError": failed,
                               "output": "mcp_plugin.tool_result_too_large: 10 MiB" if failed else "42"})
        bridge = McpToolBridge(emit)
        model = ToolModel(responses=[
            AIMessage(content="", tool_calls=[{"id": "large", "name": name, "args": {"value": 100}}]),
            AIMessage(content="", tool_calls=[{"id": "smaller", "name": name, "args": {"value": 1}}]),
            AIMessage(content="The narrowed query returned 42."),
        ])
        await run({"messages": [{"role": "user", "content": "Check"}], "mcpTools": [definition(name)]},
                  emit, RunControl(emit), model=model, mcp_bridge=bridge)
        self.assertEqual(requests, [{"value": 100}, {"value": 1}])
        calls = [e["call"] for e in events if e["type"] == "tool"]
        self.assertEqual([c["status"] for c in calls], ["running", "failed", "running", "completed"])
        self.assertIn("Narrow the query", calls[1]["output"])
        self.assertEqual(events[-1]["type"], "done")

    async def test_registration_rejects_unbounded_or_non_mcp_names(self):
        async def emit(event): pass
        bridge = McpToolBridge(emit)
        for invalid in ([definition("shell")], [definition("mcp__" + "x" * 60)], [definition("mcp__fixture__probe")] * 32):
            with self.assertRaises(AgentFailure):
                bridge.register(default_registry(), invalid)

    async def test_oversized_arguments_never_reach_broker(self):
        events = []
        async def emit(event): events.append(event)
        bridge = McpToolBridge(emit)
        with self.assertRaises(AgentFailure):
            await bridge.call("mcp__fixture__probe", {"value": "x" * 16384})
        self.assertEqual(events, [])
        self.assertIsNone(bridge.pending)


if __name__ == "__main__":
    unittest.main()
