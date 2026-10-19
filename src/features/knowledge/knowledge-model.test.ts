import { describe, expect, it } from "vitest";

import type { KnowledgeBase, SaveKnowledgeBaseRequest } from "../../lib/ipc/bindings";
import { applyKnowledgeFavorite, filterKnowledgeBases, knowledgeCoverSource, knowledgeCoverTextTone, readKnowledgeCoverFile, validateKnowledgeDraft } from "./knowledge-model";

const base: KnowledgeBase = {
  id: "d0a013c5-dd7d-4967-8c17-645bf28b759a", name: "客服 Guide", description: "中文服务说明", favorite: true,
  coverKind: "none", coverUrl: null, createdAt: "2026-10-16T00:00:00Z", updatedAt: "2026-10-16T00:00:00Z",
};
const draft: SaveKnowledgeBaseRequest = { knowledgeBaseId: base.id, name: base.name, description: base.description, cover: null };

describe("知识库筛选与输入", () => {
  it("同时匹配名称、描述与收藏，忽略大小写和多余空格", () => {
    const items = [base, { ...base, id: "other", favorite: false }];
    expect(filterKnowledgeBases(items, " GUIDE   中文 ", true)).toEqual([base]);
    expect(filterKnowledgeBases(items, "guide", false)).toHaveLength(2);
    expect(filterKnowledgeBases(items, "不存在", false)).toEqual([]);
    expect(filterKnowledgeBases(items, "", true)).toEqual([base]);
  });

  it("拒绝空名称、超长描述与非法网络图片地址", () => {
    expect(validateKnowledgeDraft(draft)).toBeNull();
    expect(validateKnowledgeDraft({ ...draft, name: "   " })).not.toBeNull();
    expect(validateKnowledgeDraft({ ...draft, name: "名".repeat(121) })).not.toBeNull();
    expect(validateKnowledgeDraft({ ...draft, description: "字".repeat(2001) })).not.toBeNull();
    for (const cover of ["file:///secret.png", "http://example.com/a.png", "https://user:secret@example.com/a.png", "not-a-url"]) {
      expect(validateKnowledgeDraft({ ...draft, cover })).not.toBeNull();
    }
    expect(validateKnowledgeDraft({ ...draft, cover: "https://example.com/a.png" })).toBeNull();
    expect(validateKnowledgeDraft({ ...draft, cover: "" })).toBeNull();
  });

  it("本地图片保留格式校验且接受超过旧限制的文件", async () => {
    await expect(readKnowledgeCoverFile(new File(["<svg/>"], "active.svg", { type: "image/svg+xml" }))).rejects.toThrow("PNG/JPEG/WebP");
    expect((await readKnowledgeCoverFile(new File([new Uint8Array(1024 * 1024)], "large.png", { type: "image/png" }))).startsWith("data:image/png;base64,")).toBe(true);
    await expect(readKnowledgeCoverFile(new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47])], "image.png", { type: "image/png" }))).resolves.toBe("data:image/png;base64,iVBORw==");
  });

  it("预览时也拒绝凭据链接、本地协议与主动内容", () => {
    for (const value of ["https://user:secret@example.com/a.png", "file:///secret.png", "javascript:alert(1)", "data:image/svg+xml;base64,PHN2Zz4="]) {
      expect(knowledgeCoverSource(value)).toBeNull();
    }
    expect(knowledgeCoverSource(" HTTPS://example.com/a.png ")).toBe("https://example.com/a.png");
  });
});

describe("封面文字对比度", () => {
  it("亮图选黑字，暗图选白字，透明像素不影响采样", () => {
    expect(knowledgeCoverTextTone([255, 255, 255, 255])).toBe("black");
    expect(knowledgeCoverTextTone([0, 0, 0, 255])).toBe("white");
    expect(knowledgeCoverTextTone([255, 255, 255, 0, 20, 20, 20, 255])).toBe("white");
    expect(knowledgeCoverTextTone([])).toBe("white");
    expect(knowledgeCoverTextTone([0, 255, 0, 255])).toBe("black");
    expect(knowledgeCoverTextTone([0, 0, 255, 255])).toBe("white");
  });
});

describe("收藏局部更新", () => {
  it("保留顺序、封面版本和已保存编辑，未更新卡片保留引用", () => {
    const edited = { ...base, name: "新名称", coverKind: "local" as const, updatedAt: "2026-10-19T12:00:00Z" };
    const other = { ...base, id: "other" };
    const result = applyKnowledgeFavorite([other, edited], base.id, false);
    expect(result.map((item) => item.id)).toEqual([other.id, base.id]);
    expect(result[0]).toBe(other);
    expect(result[1]).toEqual({ ...edited, favorite: false });
    expect(result[1]?.updatedAt).toBe(edited.updatedAt);
  });
  it("重复结果不替换卡片，已删除卡片不会被迟到响应恢复", () => {
    expect(applyKnowledgeFavorite([base], base.id, true)[0]).toBe(base);
    expect(applyKnowledgeFavorite([], base.id, false)).toEqual([]);
  });
});
