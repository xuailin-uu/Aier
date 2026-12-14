import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import type { AgentToolCall } from "../../lib/ipc/bindings";
import { AgentExecution } from "./AgentThinking";

vi.mock("radix-ui", async (importOriginal) => {
  const radix = await importOriginal<typeof import("radix-ui")>();
  return { ...radix, Collapsible: { ...radix.Collapsible,
    Root: (props: React.ComponentProps<typeof radix.Collapsible.Root>) => <radix.Collapsible.Root defaultOpen {...props} />,
  } };
});

const search: AgentToolCall = {
  id: "activity:search", name: "web_search", arguments: '{"query":"find this"}',
  output: '[{"url":"https://example.org"}]', status: "completed",
  startedAtMs: 100, durationMs: 10, textOffsetUtf16: 0,
};

it("displays the query and sources in separate expanded receipt blocks", () => {
  const html = renderToStaticMarkup(<AgentExecution calls={[search]} content="" status="streaming" />);
  expect(html).toMatch(/aria-label="参数"[\s\S]*?find this[\s\S]*?aria-label="结果"[\s\S]*?https:\/\/example\.org/);
});

it("labels the expanded MCP group with its service and each child with its tool", () => {
  const tool = { ...search, name: "mcp__docs__lookup" };
  const html = renderToStaticMarkup(<AgentExecution calls={[tool, { ...tool, id: "second" }]} content="" status="streaming" />);
  const labels = [...html.matchAll(/class="ai-chat-agent-stage__label">([^<]+)</g)].map(match => match[1]);
  expect(labels).toEqual(["docs MCP", "lookup", "lookup"]);
});

it("展开简洁进度行能按顺序读取不同工具的参数和结果", () => {
  const skill = { ...search, id: "skill", name: "skills",
    arguments: '{"request":{"action":"activate","id":"fixture-skill"}}', output: "SKILL_RESULT" };
  const clock = { ...search, id: "time", name: "current_datetime", output: "12:00" };
  const html = renderToStaticMarkup(<AgentExecution display="compact" calls={[search, skill, clock]} content="" status="streaming" />);
  expect(html.match(/data-compact="true"/g)).toHaveLength(1);
  expect(html.match(/aria-label="参数"/g)).toHaveLength(3);
  expect(html.match(/aria-label="结果"/g)).toHaveLength(3);
  expect(html).toMatch(/find this.*?https:\/\/example\.org.*?fixture-skill · 加载 Skill.*?SKILL_RESULT.*?12:00/s);
});
