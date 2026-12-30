import { afterEach, describe, expect, it, vi } from "vitest";
import { commands, type AiChatMessage_Serialize } from "../../lib/ipc/bindings";
import { artifactCategory, artifactPage, downloadArtifact } from "./chat-artifacts";

const summary = { files: 2, imageCount: 1, added: 0, removed: 0, uncounted: 2 };
const call = { id: "write", name: "execute", arguments: "{}", status: "completed" as const,
  output: null, textOffsetUtf16: 0, startedAtMs: null, durationMs: null, changeSummary: summary };
const reply: AiChatMessage_Serialize = {
  conversationId: "chat", generationKind: "chat", contextCompression: false, content: "temp.png [图片](a.png) [PDF](/work/report.pdf)",
  webSearch: null, createdAt: "2026-01-01", updatedAt: "2026-01-01",
  usage: { inputTokens: null, outputTokens: null, contextLimit: null, trimmedTurns: 0 },
  id: "reply", sequence: 3, role: "assistant", status: "completed", attachments: [], toolCalls: [call],
};

afterEach(() => vi.restoreAllMocks());
describe("conversation artifacts", () => {
  it.each([
    ["a.PNG", "图片"], ["video.WebM", "视频"], ["dir/archive.tar.gz", "压缩包"], ["document.md", "文档"],
    ["a.pdf", "PDF"], ["a.wav", "其他"], ["index.tsx", null], ["a.py", null], ["a.ps1", null],
    ["C:\\project\\node_modules\\test\\README.md", null], ["dir/.env", null],
  ])("classifies %s", (path, expected) => expect(artifactCategory(path!)).toBe(expected));

  it("reads a delivered snapshot with no project changes from the current conversation page", async () => {
    const list = vi.spyOn(commands, "listAiChatMessages");
    const noChanges = { files: 0, imageCount: 0, added: 0, removed: 0, uncounted: 0 };
    vi.spyOn(commands, "readAiAgentArtifacts").mockResolvedValue({ status: "ok",
      data: { summary: noChanges, files: ["/work/report.pdf"], images: [] } });
    const page = await artifactPage("chat", 30, null, new AbortController().signal, {
      items: [{ ...reply, toolCalls: [{ ...call, changeSummary: noChanges }] }],
      hasMore: false, nextBeforeSequence: null,
    });
    expect(list).not.toHaveBeenCalled();
    expect(page.items.map(file => file.path)).toEqual(["/work/report.pdf"]);
  });

  it("includes earlier delegations and sources without retaining unrelated conversations or reply bodies", async () => {
    const delegation = { ...call, id: "subagent:1", name: "task", changeSummary: null,
      arguments: JSON.stringify({ subagent_type: "researcher", description: "Check history" }) };
    const search = { ...call, name: "web_search", changeSummary: null,
      output: JSON.stringify([{ url: "https://example.org", title: "Source" }]) };
    const older = { ...reply, toolCalls: [delegation, search] };
    vi.spyOn(commands, "listAiChatMessages").mockResolvedValue({ status: "ok", data: {
      items: [older, { ...older, conversationId: "other" }], hasMore: false, nextBeforeSequence: null,
    } });
    const { records } = await artifactPage("chat", 30, 6, new AbortController().signal);
    expect(records).toHaveLength(1);
    expect(records[0]).not.toHaveProperty("content");
    expect(records[0]?.toolCalls[0]?.id).toBe("subagent:1");
    expect(records[0]?.sources.map(source => source.url)).toEqual(["https://example.org"]);
  });

  it("selects only final reply snapshots, skips uploads and returns the history cursor", async () => {
    const list = vi.spyOn(commands, "listAiChatMessages").mockResolvedValue({ status: "ok", data: {
      items: [{ ...reply, role: "user" }, { ...reply, status: "streaming" },
        { ...reply, toolCalls: [call, { ...call, id: "final", textOffsetUtf16: 9 }] }],
      hasMore: true, nextBeforeSequence: 2,
    } });
    const read = vi.spyOn(commands, "readAiAgentArtifacts").mockResolvedValue({ status: "ok",
      data: { summary, files: ["/work/demo.py", "/work/report.pdf"], images: ["/work/a.png", "/work/temp.png", "/work/cache.png"] } });
    const page = await artifactPage("chat", 30, 6, new AbortController().signal);
    expect(list).toHaveBeenCalledWith({ conversationId: "chat", limit: 30, beforeSequence: 6 });
    expect(read).toHaveBeenCalledExactlyOnceWith("chat", "reply", "final");
    expect(page.items.map(file => file.name)).toEqual(["a.png", "report.pdf"]);
    expect(page.next).toBe(2);
    const save = vi.spyOn(commands, "saveAiChatArtifact").mockResolvedValue({ status: "ok", data: false });
    expect(await downloadArtifact(page.items[1]!)).toBe(false);
    expect(save).toHaveBeenCalledWith("chat", "reply", "final", "/work/report.pdf");
  });

  it("keeps generated attachments but excludes screenshots and uploads", async () => {
    const image = { id: "image", messageId: "reply", fileName: "image.png", mediaType: "image/png",
      kind: "image" as const, byteSize: 42, createdAt: reply.createdAt };
    const browse = { ...call, name: "skills", changeSummary: null,
      arguments: JSON.stringify({ request: { action: "browse", screenshot: true } }) };
    vi.spyOn(commands, "listAiChatMessages").mockResolvedValue({ status: "ok", data: {
      items: [{ ...reply, attachments: [image], toolCalls: [browse] },
        { ...reply, id: "user", role: "user", attachments: [{ ...image, fileName: "input.png" }] }],
      hasMore: false, nextBeforeSequence: null,
    } });
    const page = await artifactPage("chat", 30, null, new AbortController().signal);
    expect(page.items.map(file => file.source.kind)).toEqual(["attachment"]);
    const save = vi.spyOn(commands, "saveAiChatArtifact").mockResolvedValue({ status: "ok", data: true });
    expect(await downloadArtifact(page.items[0]!)).toBe(true);
    expect(save).toHaveBeenCalledWith("chat", "reply", null, "image");
  });

  it("resolves local final links and excludes ambiguous names, remote links and unfinished attempts", async () => {
    const content = "[网页](sandbox:/work/site/index.html) [视频](out/movie%201.mp4) 归档.zip [数据](data.json) temp.py shared.pdf [外链](https://example.org/remote.png) [文件](other/cache.pdf)";
    vi.spyOn(commands, "listAiChatMessages").mockResolvedValue({ status: "ok", data: {
      items: [{ ...reply, content }, { ...reply, content, status: "cancelled" }, { ...reply, content, status: "failed" }],
      hasMore: false, nextBeforeSequence: null,
    } });
    const read = vi.spyOn(commands, "readAiAgentArtifacts").mockResolvedValue({ status: "ok",
      data: { summary, files: ["/work/site/index.html", "/work/out/movie 1.mp4", "/work/归档.zip",
        "/work/data.json", "/work/temp.py", "/work/cache.pdf", "/work/one/shared.pdf", "/work/two/shared.pdf"], images: ["/work/remote.png"] } });
    const page = await artifactPage("chat", 30, null, new AbortController().signal);
    expect(read).toHaveBeenCalledTimes(1);
    expect(page.items.map(file => file.name)).toEqual(["index.html", "movie 1.mp4", "归档.zip", "data.json"]);
  });

  it("uses the current reply output even with a same-named project file", async () => {
    const content = "[PDF](sandbox:/outputs/图纸/en.pdf) [旧版](/work/outputs/old.pdf) [不存在](/outputs/fake.pdf)";
    vi.spyOn(commands, "readAiAgentArtifacts").mockResolvedValue({ status: "ok", data: {
      summary, files: ["/project/outputs/图纸/en.pdf", "/outputs/图纸/en.pdf", "/outputs/old.pdf", "/project/outputs/fake.pdf"],
      images: [],
    } });
    const page = await artifactPage("chat", 30, null, new AbortController().signal, {
      items: [{ ...reply, content }], hasMore: false, nextBeforeSequence: null,
    });
    expect(page.items.map(file => file.path)).toEqual(["/outputs/图纸/en.pdf", "/outputs/old.pdf"]);
    const save = vi.spyOn(commands, "saveAiChatArtifact").mockResolvedValue({ status: "ok", data: true });
    await downloadArtifact(page.items[0]!);
    expect(save).toHaveBeenCalledWith("chat", "reply", "write", "/outputs/图纸/en.pdf");
  });

  it("preserves older deliverables when one snapshot is unavailable", async () => {
    const output = JSON.stringify({ exitCode: 0, error: null, artifacts: [
      { role: "deliverable", path: "old.txt", text: "ok" }, { role: "script", path: "temp.txt", text: "ignore" },
    ] });
    vi.spyOn(commands, "listAiChatMessages").mockResolvedValue({ status: "ok", data: {
      items: [reply, { ...reply, id: "old", content: "old.txt", toolCalls: [{ ...call, changeSummary: null, output }] }],
      hasMore: false, nextBeforeSequence: null,
    } });
    vi.spyOn(commands, "readAiAgentArtifacts").mockRejectedValue(new Error("unavailable"));
    const page = await artifactPage("chat", 30, null, new AbortController().signal);
    expect(page.failed).toBe(1);
    expect(page.items.map(file => file.name)).toEqual(["old.txt"]);
  });
});
