import { describe, expect, it } from "vitest";
import { commandData, knowledgeErrorMessage } from "./ipc";

describe("knowledge IPC failure feedback", () => {
  it("explains native permission and stale backend failures", () => {
    expect(knowledgeErrorMessage("list_knowledge_documents not allowed. Permissions associated with this command: allow-list-knowledge-documents")).toContain("重新启动应用");
    expect(knowledgeErrorMessage(new Error("Command list_knowledge_documents not found"))).toContain("重新启动应用");
  });
  it("keeps specific backend messages instead of hiding string rejections", () => {
    expect(knowledgeErrorMessage("无法读取文档内容")).toBe("无法读取文档内容");
    expect(knowledgeErrorMessage(new Error("文件夹读取失败"))).toBe("文件夹读取失败");
  });
  it("returns successful responses and reports typed command failures", async () => {
    await expect(commandData(Promise.resolve({ status: "ok", data: ["document"] }))).resolves.toEqual(["document"]);
    await expect(commandData(Promise.resolve({ status: "error", error: { code: "knowledge.document.read_failed", requestId: "request", message: "无法加载文档列表", retryable: true, field: null } }))).rejects.toThrow("无法加载文档列表");
  });
});
