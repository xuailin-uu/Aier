import { QueryClient, QueryClientProvider, QueryObserver } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";

import { AgentFileChanges } from "./AgentDiffPopover";
import { TeamRunContext, runEvidence } from "./TeamRunContext";

it("团队文件变更只使用相应运行的独立查询缓存", () => {
  const client = new QueryClient();
  const summary = { files: 1, added: 1, removed: 0, uncounted: 0 };
  const ids = ["thread", "message", "call"];
  client.setQueryData(["ai-agent-artifacts", ...ids], { summary: { ...summary, files: 4 } });
  const render = (team: boolean) => renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <TeamRunContext.Provider value={team}>
        <AgentFileChanges conversationId="thread" messageId="message" calls={[{
          id: "call", name: "execute", status: "completed", arguments: "{}", output: null,
          textOffsetUtf16: 0, startedAtMs: 1, durationMs: 10, changeSummary: summary,
        }]} />
      </TeamRunContext.Provider>
    </QueryClientProvider>,
  );
  expect(render(false)).toContain("4 个文件已变更");
  expect(render(true)).not.toContain("个文件已变更");
  client.setQueryData(["team-ai-agent-artifacts", ...ids], { summary });
  expect(render(true)).toContain("1 个文件已变更");
  expect(render(false)).toContain("4 个文件已变更");
  client.clear();
});

it.each([
  { team: true, revoked: false, outcome: "重新授权" },
  { team: true, revoked: true, outcome: "拒绝读取" },
  { team: false, revoked: false, outcome: "普通会话继续等待" },
])("切走后重开同一条未返回的证据 · $outcome", async ({ team, revoked }) => {
  const client = new QueryClient();
  const evidence = runEvidence(team);
  let respond = () => {};
  const first = new Promise<string>(resolve => { respond = () => resolve("旧回执"); });
  const read = vi.fn(async () => {
    if (revoked) throw new Error("无权读取");
    return { status: "ok" as const, data: "新回执" };
  }).mockImplementationOnce(async () => ({ status: "ok", data: await first }));
  const observer = () => new QueryObserver(client, {
    queryKey: [evidence.key("ai-tool-output"), "thread", "message", "call", 0],
    queryFn: context => evidence.read(context, read),
    gcTime: 0, staleTime: Infinity, retry: false,
  });
  const leave = observer().subscribe(() => {});
  const leaveSplit = observer().subscribe(() => {});
  leave();
  expect(read).toHaveBeenCalledTimes(1);
  leaveSplit();

  const current = observer();
  const received: (string | undefined)[] = [];
  const close = current.subscribe(result => received.push(result.data));
  respond();
  try {
    await vi.waitFor(() => expect(current.getCurrentResult().isPending).toBe(false));
    expect(read).toHaveBeenCalledTimes(team ? 2 : 1);
    if (team) expect(received).not.toContain("旧回执");
    if (revoked) {
      expect(current.getCurrentResult().error?.message).toBe("无权读取");
      expect(current.getCurrentResult().data).toBeUndefined();
    } else {
      expect(current.getCurrentResult().data).toBe(team ? "新回执" : "旧回执");
    }
  } finally {
    close();
    client.clear();
  }
});
