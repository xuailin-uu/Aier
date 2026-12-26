import { renderToStaticMarkup as render } from "react-dom/server";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { expect, it, vi } from "vitest";
import { conversationDisplayOrder, emptyMessagePages } from "./message-cache";
import { AgentFileChanges } from "./AgentDiffPopover";
import { ChatMessageToolbar } from "./ChatMessageToolbar";
import type { AiChatMessage } from "../../lib/ipc/bindings";

function renderToStaticMarkup(node: React.ReactElement) {
  return render(<QueryClientProvider client={new QueryClient()}>{node}</QueryClientProvider>);
}

const message: AiChatMessage = {
  id: "reply", conversationId: "chat", sequence: 2, role: "assistant", generationKind: "chat",
  status: "failed", content: "", agentFailureCode: "ai.network_failed", attachments: [], toolCalls: [],
  webSearch: null, contextCompression: false, createdAt: "2026-11-26T01:00:00Z", updatedAt: "2026-11-26T01:00:05Z",
  usage: { inputTokens: null, outputTokens: null, contextLimit: null, trimmedTurns: 0 },
};
const props = {
  onOpenSources: () => {}, message, latest: true, busy: false, copied: false, retranslating: false, branching: false, onBranch() {}, onCopy() {}, onRegenerate() {} };

it("Agent 中断后不暴露错误，也不把错误原因作为复制内容", () => {
  const html = renderToStaticMarkup(<ChatMessageToolbar {...props} />);
  expect(html).toContain("已暂停，可继续");
  expect(html).not.toMatch(/模型服务连接失败|ai-chat-message__failure|lucide-info/);
  expect(html).toMatch(/<button[^>]*aria-label="复制消息"[^>]*disabled/);
  expect(html).toContain('aria-label="重新生成消息"');
  const history = renderToStaticMarkup(<ChatMessageToolbar {...props} latest={false}
    message={{ ...message, content: "部分输出", agentFailureMessage: "不向用户显示" }} />);
  expect(history).not.toMatch(/重新生成|不向用户显示|模型服务连接失败|可继续|disabled/);
  expect(renderToStaticMarkup(<ChatMessageToolbar {...props} message={{ ...message, status: "streaming" }} />)).toBe("");
});

it("远程项目中的联网搜索属于 Agent，普通独立搜索仍保留错误提示", () => {
  const reply = { ...message, webSearch: { query: "联网", status: "completed" as const, results: [] } };
  const remote = renderToStaticMarkup(<ChatMessageToolbar {...props} message={reply} remoteProject />);
  expect(remote).toContain("已暂停，可继续");
  expect(remote).not.toContain("ai-chat-message__failure");
  expect(renderToStaticMarkup(<ChatMessageToolbar {...props} message={reply} />)).toContain("ai-chat-message__failure");
});

it("所有已结束的 AI 回复都能分支，用户消息没有分支操作", () => {
  for (const generationKind of ["chat", "translation", "imageGeneration"] as const) {
    const reply = { ...message, generationKind, status: "completed" as const };
    const html = renderToStaticMarkup(<ChatMessageToolbar {...props} latest={false} message={reply} />);
    expect(html).toContain('aria-label="创建分支聊天"');
  }
  expect(renderToStaticMarkup(<ChatMessageToolbar {...props} message={{ ...message, contextCompression: true }} />))
    .toContain('aria-label="创建分支聊天"');
  expect(renderToStaticMarkup(<ChatMessageToolbar {...props} message={{ ...message, role: "user", status: "completed", content: "hi" }} />))
    .not.toContain("创建分支聊天");
});

it("显示用户消息原始发送时间和重新生成的回复完成时间", () => {
  const sent = new Date(2026, 11, 20, 13, 14, 3).toISOString();
  const completed = new Date(2026, 11, 22, 1, 9, 38).toISOString();
  vi.useFakeTimers({ toFake: ["Date"] });
  try {
    vi.setSystemTime(new Date(2026, 11, 22, 1, 12));
    const rows = conversationDisplayOrder(emptyMessagePages([
      { ...message, id: "question", sequence: 1, role: "user", status: "completed",
        content: "还有多少天过年", createdAt: sent, updatedAt: completed },
      { ...message, status: "completed", content: "回复", createdAt: sent, updatedAt: completed },
    ]).pages);
    const user = renderToStaticMarkup(<ChatMessageToolbar {...props} message={rows[0]!} />);
    expect(user).toContain('dateTime="' + sent + '"');
    expect(user).toContain('title="发送时间 2026年12月20日 13:14:03"');
    expect(user).toContain(">星期日 13:14</time>");

    const assistant = renderToStaticMarkup(<ChatMessageToolbar {...props} message={rows[1]!} />);
    expect(assistant).toContain('dateTime="' + completed + '"');
    expect(assistant).toContain('title="生成完成时间 2026年12月22日 01:09:38"');
    expect(assistant).toContain(">01:09</time>");
  } finally {
    vi.useRealTimers();
  }
});

it("有本轮净差异时只在回复终态显示差异入口", () => {
  const change = {
    id: "change", name: "edit_file", arguments: "{}", status: "completed" as const,
    output: null, textOffsetUtf16: 0, durationMs: null, startedAtMs: null,
    changeSummary: { files: 1, added: 1, removed: 1, uncounted: 0, imageCount: 0, projectOnly: true },
  };
  expect(renderToStaticMarkup(
    <ChatMessageToolbar {...props} message={{ ...message, status: "streaming", toolCalls: [change] }} />,
  )).toBe("");
  for (const status of ["completed", "cancelled", "failed"] as const) {
    const html = renderToStaticMarkup(<ChatMessageToolbar {...props} message={{ ...message, status, toolCalls: [change] }} />);
    expect(html).toContain('aria-label="代码差异"');
    expect(html).toContain('aria-expanded="false"');
    expect(html).not.toContain('aria-haspopup="dialog"');
    expect(html).toMatch(/ai-element-message__toolbar.*<div[^>]*class="ai-chat-message__diff-panel"[^>]*>/s);
    expect(html).toMatch(/<div(?=[^>]*ai-chat-message__diff-panel)[^>]*hidden/);
    expect(html).not.toContain("正在加载变更文件");
  }
  const undo = { ...change, id: "undo", changeSummary: { files: 0, added: 0, removed: 0, uncounted: 0 } };
  expect(renderToStaticMarkup(
    <ChatMessageToolbar {...props} message={{ ...message, toolCalls: [change, undo] }} />,
  )).not.toContain('aria-label="代码差异"');
});

it("手动压缩在同一条回复尾部显示，重生成按钮保留并在压缩结束后可用", () => {
  const reply = { ...message, status: "completed" as const, content: "原始回复" };
  for (const status of ["streaming", "completed", "failed", "cancelled"] as const) {
    const compression = { ...reply, id: "compact", sequence: 4, contextCompression: true, status };
    const rows = conversationDisplayOrder(emptyMessagePages([reply, compression]).pages);
    expect(rows).toHaveLength(1);
    const row = rows[0]!;
    expect(row.contextCompressions).toEqual([compression]);
    const html = renderToStaticMarkup(<ChatMessageToolbar {...props} message={row} busy={status === "streaming"} />);
    const button = html.match(/<button[^>]*aria-label="重新生成消息"[^>]*>/)?.[0];
    expect(button).toBeDefined();
    expect(button?.includes("disabled")).toBe(status === "streaming");
  }
});

it("只有图片产物时不展示代码差异入口", () => {
  const html = renderToStaticMarkup(<ChatMessageToolbar {...props} message={{ ...message, status: "completed",
    content: "图片已生成", toolCalls: [{ id: "call", name: "execute", arguments: "{}", output: null,
      status: "completed", startedAtMs: 0, durationMs: 4, textOffsetUtf16: 0,
      changeSummary: { files: 0, imageCount: 2, uncounted: 0, added: 0, removed: 0 } }] }} />);
  expect(html).not.toContain("代码差异");
});

it.each([undefined, 0])("历史回执按项目快照纠正统计，排除图片和工作区文件，旧图片计数 %s", (imageCount) => {
  const old: AiChatMessage = { ...message, status: "completed", content: "已完成", toolCalls: [{
    id: "saved", name: "execute", arguments: "{}", output: null, status: "completed",
    startedAtMs: 0, durationMs: 4, textOffsetUtf16: 0, changeSummary: { files: 2, added: 0, removed: 0, uncounted: 2, ...(imageCount === undefined ? {} : { imageCount }) },
  }] };
  const client = new QueryClient();
  client.setQueryData(["ai-agent-artifacts", "chat", "reply", "saved"], {
    images: ["/work/first.png", "/work/second.jpg"],
    summary: { imageCount: 2, files: 0, uncounted: 0, added: 0, removed: 0 },
  });
  const html = render(<QueryClientProvider client={client}>
    <AgentFileChanges conversationId="chat" messageId="reply" calls={old.toolCalls} />
    <ChatMessageToolbar {...props} message={old} />
  </QueryClientProvider>);
  expect(html).not.toContain("ai-chat-agent-pictures");
  expect(html).not.toContain("代码差异");
  expect(html).not.toContain("个文件已变更");
});

it("在时间前展示实际引用的网页数量，同站点只展示一个图标", () => {
  const reply: AiChatMessage = { ...message, status: "completed", content: "数据[1]", webSearch: {
    status: "completed", query: "数据",
    results: [1, 2, 3].map(index => ({ index, title: "标题", url: "https://example.org/" + index,
      snippet: "", publishedAt: null, provider: "tavily", parseStatus: "notRequested", includedInSummary: index !== 2 })),
  } };
  const html = renderToStaticMarkup(<ChatMessageToolbar {...props} message={reply} />);
  expect(html).toContain("查看 2 条来源");
  expect(html.indexOf("ai-chat-source-pill")).toBeLessThan(html.indexOf("<time"));
  expect(html.split("ai-chat-source-pill")[1]?.split("</button>")[0]?.match(/<svg/g)).toHaveLength(1);
});

it.each(["imageGeneration", "translation"] as const)("%s 失败原因紧随摘要，时间只出现在工具栏", generationKind => {
  const html = renderToStaticMarkup(<ChatMessageToolbar {...props}
    message={{ ...message, generationKind, agentFailureMessage: "连接超时，请稍后重试" }} />);
  expect(html).toMatch(/模型服务连接失败.*lucide-info.*连接超时，请稍后重试.*ai-element-message__toolbar.*<time/s);
  expect(html.match(/<time/g)).toHaveLength(1);
});

it("独立命令不重复错误摘要，手动停止 Agent 后保留时间和继续提示", () => {
  const html = renderToStaticMarkup(<ChatMessageToolbar {...props}
    prompt={{ ...message, role: "user", content: "/计划模式 安排工作" }} />);
  expect(html.match(/模型服务连接失败/g)).toHaveLength(1);
  const cancelled = renderToStaticMarkup(<ChatMessageToolbar {...props} message={{ ...message, status: "cancelled", agentFailureCode: null }} />);
  expect(cancelled).toMatch(/已暂停，可继续.*ai-element-message__toolbar.*<time/s);
  expect(cancelled).not.toContain("ai-chat-message__failure");
});
