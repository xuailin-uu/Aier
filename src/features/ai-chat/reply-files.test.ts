import { afterEach, expect, it, vi } from "vitest";
import { commands } from "../../lib/ipc/bindings";
import { replyFileChecker } from "./ReplyContextMenu";
import { languageIcon } from "../../components/ai-elements/language-icon";

afterEach(() => vi.restoreAllMocks());

it("同一轮渲染只批量查询唯一候选路径，下一次重新核验", async () => {
  const read = vi.spyOn(commands, "availableAiReplyFiles")
    .mockResolvedValueOnce({ status: "ok", data: ["docs/a.md"] })
    .mockResolvedValueOnce({ status: "ok", data: [] });
  const check = replyFileChecker("conversation");
  expect(await Promise.all([check("docs/a.md"), check("missing.txt"), check("docs/a.md")])).toEqual([true, false, true]);
  expect(read).toHaveBeenCalledExactlyOnceWith("conversation", ["docs/a.md", "missing.txt"]);
  expect(await check("docs/a.md")).toBe(false);
});

it("宿主拒绝或不可用时保留原文", async () => {
  vi.spyOn(commands, "availableAiReplyFiles").mockRejectedValue(new Error("denied"));
  expect(await replyFileChecker("chat")("a.md")).toBe(false);
});

it("常用语言别名使用本地图标，未知语言不请求外部地址", () => {
  for (const [short, canonical] of [["py", "python"], ["ts", "typescript"], ["js", "javascript"],
    ["c++", "cplusplus"], ["pwsh", "powershell"], ["sh", "bash"]] as const) {
    expect(languageIcon(short)).toBeTruthy();
    expect(languageIcon(short)).toBe(languageIcon(canonical));
  }
  expect(languageIcon("https://example.org/file.svg")).toBeUndefined();
});

it("仅从当前回复的成果快照匹配下载路径，不回退到项目或其他会话", async () => {
  const read = vi.spyOn(commands, "readAiAgentArtifacts").mockResolvedValueOnce({ status: "ok", data: {
    summary: { files: 0, added: 0, removed: 0, uncounted: 0 },
    files: ["/outputs/图纸/en.pdf", "/project/outputs/private.pdf"], images: ["/outputs/logo.png"],
  } }).mockRejectedValue(new Error("forbidden"));
  const project = vi.spyOn(commands, "availableAiReplyFiles");
  const receipt = { messageId: "reply", callId: "write" };
  const check = replyFileChecker("chat", receipt);
  expect(await Promise.all([check("/outputs/图纸/en.pdf"), check("/outputs/logo.png"), check("/outputs/private.pdf")]))
    .toEqual([true, true, false]);
  expect(read).toHaveBeenCalledExactlyOnceWith("chat", "reply", "write");
  expect(await replyFileChecker("other", receipt)("/outputs/图纸/en.pdf")).toBe(false);
  expect(await replyFileChecker("chat")("/outputs/图纸/en.pdf")).toBe(false);
  expect(project).not.toHaveBeenCalled();
});
