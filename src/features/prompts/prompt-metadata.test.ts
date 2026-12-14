import { afterEach, describe, expect, it, vi } from "vitest";

import { commands } from "../../lib/ipc/bindings";
import { commitPromptMetadata, PromptCommandError } from "./ipc";

const item = { id: "item", name: "开发", createdAt: "2026-01-01", updatedAt: "2026-01-01" };
const saved = { status: "ok", data: item } as const;
const removed = { status: "ok", data: { ok: true } } as const;

afterEach(() => vi.restoreAllMocks());

describe("提示词分类和标签的表格操作", () => {
  it("分类的新建、改名与解除关联使用分类命令", async () => {
    const create = vi.spyOn(commands, "createPromptCategory").mockResolvedValue(saved);
    const rename = vi.spyOn(commands, "updatePromptCategory").mockResolvedValue(saved);
    const remove = vi.spyOn(commands, "deletePromptCategory").mockResolvedValue(removed);
    await commitPromptMetadata("category", { type: "create", name: item.name });
    await commitPromptMetadata("category", { type: "rename", id: item.id, name: "测试" });
    await commitPromptMetadata("category", { type: "delete", id: item.id });
    expect(create).toHaveBeenCalledExactlyOnceWith({ name: "开发" });
    expect(rename).toHaveBeenCalledExactlyOnceWith({ categoryId: item.id, name: "测试" });
    expect(remove).toHaveBeenCalledExactlyOnceWith({ categoryId: item.id });
  });

  it("标签的新建、改名与解除关联使用标签命令", async () => {
    const create = vi.spyOn(commands, "createPromptTag").mockResolvedValue(saved);
    const rename = vi.spyOn(commands, "updatePromptTag").mockResolvedValue(saved);
    const remove = vi.spyOn(commands, "deletePromptTag").mockResolvedValue(removed);
    await commitPromptMetadata("tag", { type: "create", name: item.name });
    await commitPromptMetadata("tag", { type: "rename", id: item.id, name: "测试" });
    await commitPromptMetadata("tag", { type: "delete", id: item.id });
    expect(create).toHaveBeenCalledExactlyOnceWith({ name: "开发" });
    expect(rename).toHaveBeenCalledExactlyOnceWith({ tagId: item.id, name: "测试" });
    expect(remove).toHaveBeenCalledExactlyOnceWith({ tagId: item.id });
  });

  it("把宿主拒绝交给当前行显示，等待用户更正", async () => {
    const create = vi.spyOn(commands, "createPromptTag").mockResolvedValue({
      status: "error",
      error: { code: "duplicate", message: "标签已存在", field: "name", requestId: "test", retryable: false },
    });
    const result = commitPromptMetadata("tag", { type: "create", name: item.name });
    await expect(result).rejects.toBeInstanceOf(PromptCommandError);
    await expect(result).rejects.toThrow("标签已存在");
    expect(create).toHaveBeenCalledTimes(1);
  });
});
