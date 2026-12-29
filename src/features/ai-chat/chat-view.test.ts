import { describe, expect, it, vi } from "vitest";
import { commands, type AiChatView, type AiSideSession } from "../../lib/ipc/bindings";
import { acquireWorkspaceLease } from "../../lib/workspace-resources";
import { SideSessions, chatBlocked, createViewTransfer } from "./chat-view";
import { createCompanionTab, emptyCompanionTab } from "./companion-panel-model";
import { appendReasoning, reasoningBoundary, restoreReasoning, snapshotReasoning } from "./reasoning-stream";

const session = (input: string): AiSideSession => ({
  input, attachments: [], messages: [], selectedModelId: null, extraBodySelections: {},
  assistantMessageId: null, taskId: null,
});
const view: AiChatView = {
  version: 1, input: "main", conversationId: "main", attachments: [], command: "planMode",
  translationMode: false, translationProvider: null, translationTargetLanguage: "",
  imageModelId: null, imageOptions: {}, extraBody: {}, teamDrafts: {}, queue: [],
  recent: [], acknowledgedFailures: [], teamPosition: null, creations: null,
  companionView: "closed", activeTabId: "empty", tabs: [{ id: "empty", session: null }],
};

describe("会话交接", () => {
  it("确认丢失后重试沿用同一窗口、版本和草稿，不回读旧快照", async () => {
    const save = vi.spyOn(commands, "saveAiChatView")
      .mockRejectedValueOnce(new Error("transport"))
      .mockResolvedValue({ status: "ok", data: null });
    const read = vi.spyOn(commands, "readAiChatView");
    try {
      const retry = createViewTransfer("same-window", view);
      await expect(retry()).rejects.toThrow("transport");
      await retry();
      const next = { ...view, input: "new draft" };
      await createViewTransfer("same-window", next)();
      const sequence = save.mock.calls[0]![1];
      expect(save.mock.calls).toEqual([
        ["same-window", sequence, view], ["same-window", sequence, view], ["same-window", sequence + 1, next],
      ]);
      expect(read).not.toHaveBeenCalled();
    } finally {
      save.mockRestore();
      read.mockRestore();
    }
  });

  it("保留空侧栏，未确认的浏览器和终端阻止交接", () => {
    const sessions = new SideSessions(view);
    expect(sessions.restore()).toEqual({ activeTabId: "empty", tabs: [emptyCompanionTab("empty")] });
    expect(sessions.snapshot([createCompanionTab("browser", "tab")])).toBeNull();
    expect(sessions.snapshot([createCompanionTab("projectTerminal", "tab")])).toBeNull();
    expect(sessions.snapshot([createCompanionTab("chat", "tab")])).toBeNull();
    expect(sessions.snapshot([emptyCompanionTab("empty")])).toEqual(view.tabs);
  });

  it("旧组件释放只注销自己，只有用户关闭标签才终止对应任务", async () => {
    const sessions = new SideSessions({ ...view, tabs: [{ id: "a", session: session("a") }, { id: "b", session: session("b") }] });
    const close = vi.fn(async () => undefined);
    const detach = sessions.attach("a", { close, snapshot: () => session("old") });
    const replacement = vi.fn(async () => undefined);
    sessions.attach("a", { close: replacement, snapshot: () => session("new") });
    sessions.attach("b", { close, snapshot: () => session("b") });
    detach();
    expect(close).not.toHaveBeenCalled();
    expect(replacement).not.toHaveBeenCalled();
    const tabs = sessions.restore()!.tabs;
    expect(sessions.snapshot(tabs)?.map(tab => tab.session?.input)).toEqual(["new", "b"]);
    await sessions.close("a");
    expect(replacement).toHaveBeenCalledTimes(1);
    expect(close).not.toHaveBeenCalled();
  });

  it("截断重接不会倒退本地内容，继续接收与再次移交都保留不完整标记", () => {
    const snapshot = { ...snapshotReasoning(appendReasoning(undefined, "first", false))!, incomplete: true };
    for (const draft of [false, true]) {
      const local = appendReasoning(undefined, "first + live", draft);
      const restored = restoreReasoning(snapshot, draft, local);
      expect(restored?.raw).toBe(local.raw);
      const more = appendReasoning(reasoningBoundary(restored), "more", draft);
      const handoff = snapshotReasoning(more)!;
      expect(handoff.incomplete).toBe(true);
      expect(restoreReasoning(handoff, draft)?.incomplete).toBe(true);
      expect(snapshotReasoning(restoreReasoning({ ...snapshot, parts: [] }, draft))?.incomplete).toBe(true);
    }
    const short = appendReasoning(undefined, "fir", false);
    expect(restoreReasoning(snapshot, false, short)?.raw).toBe("first");
  });

  it("思考片段保持工具与 UTF-16 正文位置，再附着时不重复拼接", () => {
    const first = appendReasoning(undefined, "first", false);
    const last = appendReasoning(reasoningBoundary(first), "second", false,
      { toolCount: 2, textOffsetUtf16: "a🚀".length });
    const snapshot = snapshotReasoning(last)!;
    expect(restoreReasoning(snapshot, false)).toEqual(last);
    expect(restoreReasoning(snapshot, true)).toEqual({ raw: "second", draft: true, boundary: false });
    expect(appendReasoning(restoreReasoning(snapshot, false), "!", false).raw).toBe("firstsecond!");
  });
});

it("keeps a team editor out of the chat handoff without retaining unrelated prompt drafts", () => {
  const releasePrompt = acquireWorkspaceLease("/ai/prompt", "dirty");
  const releaseChat = acquireWorkspaceLease("/ai/chat", "consumer");
  const releaseTeam = acquireWorkspaceLease("/ai/chat", "dirty");
  try {
    expect(chatBlocked()).toBe(true);
    releaseTeam();
    expect(chatBlocked()).toBe(false);
  } finally {
    releaseTeam();
    releaseChat();
    releasePrompt();
  }
});

it("证据侧栏只交接本轮来源与当前编号，恢复时不新建侧聊", () => {
  const knowledge = { index: 3, receipts: [] };
  const sessions = new SideSessions({ ...view, activeTabId: "evidence",
    tabs: [{ id: "evidence", session: null, knowledge }] });
  const restored = sessions.restore()!;
  expect(restored.activeTabId).toBe("evidence");
  expect(restored.tabs[0]).toMatchObject({ kind: "knowledge", knowledge });
  expect(sessions.snapshot(restored.tabs)).toEqual([{ id: "evidence", session: null, knowledge }]);
});
