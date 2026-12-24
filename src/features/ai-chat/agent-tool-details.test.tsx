import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import type { AgentToolCall } from "../../lib/ipc/bindings";
import { AgentExecution, SubagentExecution } from "./AgentThinking";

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

it("侧栏按父调用 ID 展示所选子智能体及其工具回执", () => {
  const delegate: AgentToolCall = {
    ...search, id: "subagent:first", name: "task",
    arguments: '{"subagent_type":"researcher","description":"查找来源"}', output: "FIRST_REPORT",
  };
  const other: AgentToolCall = { ...delegate, id: "subagent:second", output: "OTHER_REPORT" };
  const children = [
    { ...search, id: "first-search", parentCallId: delegate.id, output: "FIRST_SOURCE" },
    { ...search, id: "second-search", parentCallId: other.id, output: "OTHER_SOURCE" },
  ];
  const html = renderToStaticMarkup(
    <SubagentExecution calls={[delegate, other, ...children]} callId={delegate.id} status="completed" />,
  );
  expect(html).toContain("查找来源");
  expect(html).toContain("FIRST_SOURCE");
  expect(html).toContain("FIRST_REPORT");
  expect(html).not.toContain("OTHER_SOURCE");
  expect(html).not.toContain("OTHER_REPORT");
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

it("展开 Skill 回执时显示名称，参数和结果均不显示用户级前缀", () => {
  const skill: AgentToolCall = { ...search, id: "skill", name: "skills",
    arguments: JSON.stringify({ request: { action: "activate", id: "$user/sharpen" } }),
    output: "loaded $user/sharpen",
  };
  const html = renderToStaticMarkup(<AgentExecution calls={[skill]} content="" status="completed" />);
  expect(html).toContain("sharpen · 加载 Skill");
  expect(html).toContain("loaded sharpen");
  expect(html).not.toContain("$user/");
  expect(skill.arguments).toContain("$user/sharpen");
});

const picture = (name: string): AgentToolCall => ({
  ...search, id: name, name: "read_file", arguments: JSON.stringify({ file_path: "/work/" + name }),
  output: JSON.stringify([{ type: "image", mimeType: "image/png", path: "/work/" + name, bytes: 234 }]),
});

it.each(["compact", "detailed"] as const)("连续查看图片在 %s 下使用横向图片组，不渲染参数或结果", display => {
  const html = renderToStaticMarkup(<QueryClientProvider client={new QueryClient()}>
    <AgentExecution display={display} imageOwner={{ conversationId: "chat", messageId: "reply" }}
      calls={[picture("first.PNG"), picture("next.webp")]} content="" status="streaming" />
  </QueryClientProvider>);
  expect(html.match(/class="ai-chat-agent-pictures__row"/g)).toHaveLength(1);
  expect(html.match(/class="ai-chat-agent-picture"/g)).toHaveLength(2);
  expect(html).toContain("下一张图片");
  expect(html).toContain("上一张图片");
  expect(html).not.toMatch(/aria-label="(参数|结果)"/);
});

it("图片操作之间的失败仍可查看原因，两个图片组保持顺序", () => {
  const failed: AgentToolCall = { ...picture("failed.jpg"), status: "failed", output: "FILE_NOT_FOUND" };
  const html = renderToStaticMarkup(<QueryClientProvider client={new QueryClient()}>
    <AgentExecution calls={[picture("first.png"), failed, picture("last.webp")]} content="" status="streaming" />
  </QueryClientProvider>);
  expect(html.match(/class="ai-chat-agent-pictures__row"/g)).toHaveLength(2);
  expect(html).toMatch(/title="first.png".*FILE_NOT_FOUND.*title="last.webp"/s);
});

it("查看图片支持内联图片内容并拒绝远程图片地址", () => {
  const output = JSON.stringify([
    { type: "image", mimeType: "image/png", data: "iVBORw0KGgo=" },
    { type: "image_url", image_url: { url: "data:image/jpeg;base64,/9j/2Q==" } },
    { type: "image_url", image_url: { url: "https://example.org/remote.jpg" } },
  ]);
  const html = renderToStaticMarkup(<QueryClientProvider client={new QueryClient()}>
    <AgentExecution calls={[{ ...picture("inline"), name: "view_image", output }]} content="" status="streaming" />
  </QueryClientProvider>);
  expect(html.match(/class="ai-chat-agent-picture"/g)).toHaveLength(2);
  expect(html).not.toContain("https://example.org");
  expect(html).not.toMatch(/aria-label="(参数|结果)"/);
});

it("网页截图不展示查看图片切换器，保留工具详情", () => {
  const shot: AgentToolCall = { ...picture("capture"), name: "skills",
    arguments: JSON.stringify({ request: { action: "browse", screenshot: true } }) };
  const html = renderToStaticMarkup(<QueryClientProvider client={new QueryClient()}>
    <AgentExecution calls={[shot, search]} content="" status="streaming" />
  </QueryClientProvider>);
  expect(html).not.toContain("ai-chat-agent-pictures");
  expect(html.match(/aria-label="参数"/g)).toHaveLength(2);
  expect(html.match(/aria-label="结果"/g)).toHaveLength(2);
});
