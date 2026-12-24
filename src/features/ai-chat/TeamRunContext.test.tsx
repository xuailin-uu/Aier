import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";

import { AgentFileChanges } from "./AgentDiffPopover";
import { TeamRunContext } from "./TeamRunContext";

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
