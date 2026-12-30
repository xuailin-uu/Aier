import { afterEach, describe, expect, it, vi } from "vitest";
import { isSendKey } from "./composer-preferences";
import { predictionSource, requestPrediction, type Turn } from "./next-message";
import { commands } from "../../lib/ipc/bindings";
import { parseChatPreferences } from "../../stores/chat-preferences";
import { readReplyFileFragment, replyFileFragment, replyFilePath } from "../../components/markdown/reply-file";

describe("AI 对话偏好", () => {
  it("保留旧行为，损坏、未知字段或版本回退", () => {
    const preferences = { sendKey: "ctrlEnter", fileTarget: "fileExplorer", showContext: false, predictions: true };
    expect(parseChatPreferences(JSON.stringify({ version: 1, ...preferences }))).toEqual({ ...preferences, linkTarget: "preview" });
    const next = { ...preferences, fileTarget: "preview", linkTarget: "browser" };
    expect(parseChatPreferences(JSON.stringify({ version: 2, ...next }))).toEqual(next);
    for (const raw of [null, "{", JSON.stringify({ version: 2, ...preferences }), JSON.stringify({ version: 1, ...preferences, extra: 1 })]) {
      expect(parseChatPreferences(raw)).toEqual({ sendKey: "enter", fileTarget: "preview", linkTarget: "preview", showContext: true, predictions: false });
    }
  });

  it("旧版文件偏好保留默认应用，网页使用右侧预览", () => {
    const prior = { version: 1, sendKey: "enter", fileTarget: "defaultApp", predictions: false, showContext: true };
    expect(parseChatPreferences(JSON.stringify(prior))).toMatchObject({ fileTarget: "defaultApp", linkTarget: "preview" });
  });

  it("区分换行与发送，不拦截其他组合键", () => {
    const enter = { key: "Enter", ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
    expect(isSendKey(enter, "enter")).toBe(true);
    expect(isSendKey(enter, "ctrlEnter")).toBe(false);
    expect(isSendKey({ ...enter, ctrlKey: true }, "ctrlEnter")).toBe(true);
    for (const change of [{ shiftKey: true }, { altKey: true }, { metaKey: true }, { key: "Tab" }]) {
      expect(isSendKey({ ...enter, ...change }, "enter")).toBe(false);
    }
  });
});

describe("本机文件标记", () => {
  it.each(["财务表.XLSX", "说明.docx", "演示.pptx", "音乐.flac", "视频.webm", "图片.avif", "文档.pdf"])(
    "识别行内文件预览 %s", path => expect(replyFilePath(path, true)).toBe(path),
  );

  it("保留文件名、空格和绝对路径，剥离行号", () => {
    expect(readReplyFileFragment(replyFileFragment("sandbox:/outputs/图纸%201.pdf") ?? "")).toBe("/outputs/图纸 1.pdf");
    expect(replyFilePath("/work/outputs/图纸.pdf")).toBe("/outputs/图纸.pdf");
    expect(replyFilePath("sandbox:/outputs/../private.pdf")).toBeNull();
    expect(replyFilePath("sandbox:/project/private.pdf")).toBeNull();
    expect(replyFilePath("src/app.ts:2:3")).toBe("src/app.ts");
    expect(replyFilePath("file:///D:/proj/file%20name.ts#L7")).toBe("D:/proj/file name.ts");
    expect(replyFilePath("D:\\proj\\说明.md")).toBe("D:/proj/说明.md");
    expect(readReplyFileFragment(replyFileFragment("./说明.md") ?? "")).toBe("./说明.md");
    expect(replyFilePath("file.txt", true)).toBe("file.txt");
    expect(replyFilePath("/project/src/app.tsx", true)).toBe("/project/src/app.tsx");
    expect(replyFilePath("a/".repeat(1900) + "unknown", true)).toBeNull();
    expect(readReplyFileFragment(replyFileFragment("doc/a%20b.md") ?? "")).toBe("doc/a b.md");
    expect(readReplyFileFragment("#toolbox-reply-file=..%2Fchild.md")).toBeNull();
    expect(replyFileFragment("bad\ud800.md")).toBeNull();
  });
  it.each(["https://example.com/file.md", "javascript:run.js", "//server/data.md", "file://server/x.pdf",
    "aaa%0a.md", "../a.txt", "%2E%2E/a.json", "tag", "#L3", "mailto:name@example.com"])("排除 %s", value => {
    expect(replyFilePath(value)).toBeNull();
  });
});

describe("下一条输入建议", () => {
  const user: Turn = { id: "u", role: "user", status: "completed", content: "苹果有哪些营养成分？" };
  const reply: Turn = { id: "r", role: "assistant", status: "completed", content: "含有膳食纤维和维生素。" };
  const source = { kind: "conversation", conversationId: "a", replyId: "r" } as const;
  afterEach(() => vi.restoreAllMocks());

  it("主对话仅传宿主可复核的 ID，不接受跨会话消息", () => {
    const stored = { ...reply, conversationId: "a" };
    expect(predictionSource([stored], "a")).toEqual(source);
    expect(predictionSource([stored], "b")).toBeNull();
    expect(predictionSource([user, stored], null)).toBeNull();
  });

  it.each(["streaming", "cancelled", "failed"] as const)("跳过 %s 回复", status => {
    expect(predictionSource([user, { ...reply, status }], null)).toBeNull();
  });

  it("忽略空回复、压缩、翻译、图片和未完成的问答", () => {
    for (const last of [user, { ...reply, content: " " }, { ...reply, contextCompression: true },
      { ...reply, generationKind: "translation" as const }, { ...reply, generationKind: "imageGeneration" as const }]) {
      expect(predictionSource([user, last], null)).toBeNull();
    }
    expect(predictionSource([reply], null)).toBeNull();
  });

  it("临时侧聊保留多轮正文和短追问，剔除附件、工具回执与失败消息", () => {
    const first = { ...user, attachments: ["private"] };
    const answer = { ...reply, toolCalls: ["private"] };
    expect(predictionSource([first, { ...reply, status: "failed" }, answer,
      { ...user, content: "具体点" }, { ...reply, content: "每100克含有约2.4克膳食纤维。" }], null))
      .toEqual({ kind: "transient", messages: [
        { role: "user", content: user.content }, { role: "assistant", content: reply.content },
        { role: "user", content: "具体点" }, { role: "assistant", content: "每100克含有约2.4克膳食纤维。" },
      ] });
  });

  it("模型生成的建议原样传给输入框，没有本地模板", async () => {
    const text = "苹果去皮后还剩多少膳食纤维？";
    const predict = vi.spyOn(commands, "predictAiMessage").mockResolvedValue({ status: "ok", data: text });
    const receive = vi.fn();
    requestPrediction(source, "model", receive);
    await vi.waitFor(() => expect(receive).toHaveBeenCalledWith(text));
    expect(predict).toHaveBeenCalledWith({ source, modelConfigId: "model", requestId: expect.any(String) });
  });

  it("关闭输入建议或切换会话后取消请求并忽略旧结果", async () => {
    let finish!: (value: { status: "ok"; data: string }) => void;
    const predict = vi.spyOn(commands, "predictAiMessage")
      .mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    const cancel = vi.spyOn(commands, "cancelAiPrediction").mockResolvedValue({ status: "ok", data: null });
    const receive = vi.fn();
    const stop = requestPrediction(source, "model", receive);
    await Promise.resolve();
    stop();
    stop();
    expect(cancel).toHaveBeenCalledExactlyOnceWith(predict.mock.calls[0]?.[0].requestId);
    finish({ status: "ok", data: "旧结果" });
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(receive).not.toHaveBeenCalled();
  });

  it("挂载后立即清理不请求模型", async () => {
    const predict = vi.spyOn(commands, "predictAiMessage");
    requestPrediction(source, "model", vi.fn())();
    await Promise.resolve();
    expect(predict).not.toHaveBeenCalled();
  });

  it("模型异常时不编造建议", async () => {
    vi.spyOn(commands, "predictAiMessage").mockRejectedValue(new Error("offline"));
    const receive = vi.fn();
    requestPrediction(source, "model", receive);
    await vi.waitFor(() => expect(receive).toHaveBeenCalledWith(null));
  });
});
