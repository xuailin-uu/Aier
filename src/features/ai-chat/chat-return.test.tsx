import { WorkspaceProtectionProvider } from "../../components/shell/WorkspaceProtection";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { MemoryRouter } from "react-router-dom";
import { expect, it, vi } from "vitest";
import { createCommitHost } from "../../../test/react-commit-host";
import { commands } from "../../lib/ipc/bindings";
import { AiChatPage } from "./AiChatPage";
import { messageQueryKey, type MessagePages } from "./message-cache";

vi.mock("../../components/ui", async importOriginal => ({
  ...await importOriginal<typeof import("../../components/ui")>(), ResizablePanelGroup: () => null,
}));
vi.mock("@tauri-apps/api/core", async importOriginal => ({
  ...await importOriginal<typeof import("@tauri-apps/api/core")>(), Channel: class { id = 1; },
}));

it("恢复空闲会话时核对宿主任务，不因重新挂载或没有活动订阅重读历史", async () => {
  vi.useFakeTimers();
  const { root } = createCommitHost();
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: 10_000, retry: false } } });
  const stamp = "2026-12-26T00:00:00Z";
  const session = { id: "chat", title: "会话", groupId: null, agentMode: false, isPinned: false,
    modelConfigId: null, createdAt: stamp, updatedAt: stamp, messageCount: 0 };
  const groups = vi.spyOn(commands, "listAiChatGroups").mockResolvedValue({ status: "ok", data: [] });
  const list = vi.spyOn(commands, "listAiChatConversations").mockResolvedValue({ status: "ok",
    data: { items: [session], hasMore: false, included: null, nextCursor: null, activeTasks: [] } });
  const messages = vi.spyOn(commands, "listAiChatMessages").mockResolvedValue({ status: "ok",
    data: { items: [], hasMore: false, nextBeforeSequence: null } });
  vi.spyOn(commands, "subscribeAiChatTask").mockResolvedValue({ status: "error", error: {
    code: "ai.chat_task_not_found", requestId: "idle", message: "没有运行中的任务", retryable: false, field: null,
  } });
  async function visit() {
    await act(async () => root.render(<MemoryRouter initialEntries={["/ai/chat"]}>
      <QueryClientProvider client={client}><WorkspaceProtectionProvider><AiChatPage /></WorkspaceProtectionProvider></QueryClientProvider>
    </MemoryRouter>));
    await act(async () => vi.advanceTimersByTimeAsync(10));
    await act(() => root.render(null));
  }
  try {
    await visit();
    await visit();
    expect([list.mock.calls.length, groups.mock.calls.length, messages.mock.calls.length]).toEqual([2, 1, 1]);
    list.mockResolvedValue({ status: "ok", data: {
      items: [{ ...session, updatedAt: "2026-12-26T00:01:00Z" }], hasMore: false, included: null, nextCursor: null,
    } });
    await visit();
    expect(messages).toHaveBeenCalledTimes(2);

    // A conversation with history loaded backwards stores its oldest cursor first.
    const key = messageQueryKey(session.id);
    const page = { items: [], hasMore: true, nextBeforeSequence: 30 };
    client.setQueryData<MessagePages>(key, { pages: [page, page], pageParams: [60, null] });
    await client.invalidateQueries({ queryKey: key });
    await visit();
    expect(messages).toHaveBeenCalledTimes(3);
    expect(messages.mock.calls.at(-1)?.[0].beforeSequence).toBeNull();
  } finally {
    await act(() => root.unmount());
    client.clear();
    vi.restoreAllMocks();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  }
});
