import { describe, expect, it } from "vitest";
import { appendReplySelection, maxReplySelectionBytes, replyLinkUrl, selectedReplyText } from "./message-context-actions";

describe("回复链接与选区操作", () => {
  it("保留 HTTP/HTTPS 链接的路径、查询和片段", () => {
    expect(replyLinkUrl("https://example.com/docs?q=hello#part")).toBe("https://example.com/docs?q=hello#part");
    expect(replyLinkUrl("http://localhost:3000")).toBe("http://localhost:3000/");
  });

  it.each(["javascript:alert(1)", "file:///C:/Windows", "data:text/html,test",
    "//example.com", "/relative", "https://user:secret@example.com", "https://example.com/\n",
    "https://example.com/" + "x".repeat(4096)])("拒绝不安全或无效的链接 %#", (url) => {
    expect(replyLinkUrl(url)).toBeNull();
  });

  it("追加选区时保留已有草稿和选区内部换行", () => {
    expect(appendReplySelection("已有问题", "引用\n第二行")).toBe("已有问题\n\n引用\n第二行");
    expect(appendReplySelection("", "引用")).toBe("引用");
  });

  it("按照 UTF-8 字节限制草稿，不截断或覆盖原文", () => {
    expect(appendReplySelection("", "x".repeat(maxReplySelectionBytes))).toHaveLength(maxReplySelectionBytes);
    expect(() => appendReplySelection("草稿", "x".repeat(maxReplySelectionBytes))).toThrow();
    expect(() => appendReplySelection("", "中".repeat(maxReplySelectionBytes / 2))).toThrow();
  });

  it("只捕获当前回复中右键点覆盖的选区，键盘菜单保留选区", () => {
    const inside = {} as Node;
    const outside = {} as Node;
    const root = { contains: (node: Node) => node === inside } as unknown as HTMLElement;
    const selection = {
      isCollapsed: false, rangeCount: 1, anchorNode: inside, focusNode: inside,
      toString: () => "  选中文字  ",
      getRangeAt: () => ({ getClientRects: () => [{ left: 10, right: 50, top: 10, bottom: 30 }] }),
    } as unknown as Selection;
    expect(selectedReplyText(root, selection, 20, 20)).toBe("选中文字");
    expect(selectedReplyText(root, selection, 60, 20)).toBe("");
    expect(selectedReplyText(root, selection, 0, 0)).toBe("选中文字");
    expect(selectedReplyText(root, { ...selection, focusNode: outside } as Selection, 20, 20)).toBe("");
    expect(selectedReplyText(root, { ...selection, isCollapsed: true } as Selection, 20, 20)).toBe("");
    expect(selectedReplyText(root, null, 20, 20)).toBe("");
  });
});
