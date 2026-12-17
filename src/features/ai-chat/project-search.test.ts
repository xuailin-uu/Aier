import { afterEach, describe, expect, it, vi } from "vitest";
import { commands } from "../../lib/ipc/bindings";
import { searchProject } from "./project-search";
import { createDraftStore, type FileDraft } from "./use-file-draft";

afterEach(() => vi.restoreAllMocks());

describe("项目目录", () => {
  it("按文件名递归查找，保留同名文件，跳过不可访问目录且不读取正文", async () => {
    const search = vi.spyOn(commands, "searchAiProjectFiles");
    vi.spyOn(commands, "listAiProjectFiles").mockImplementation(async ({ relativePath }) => {
      if (relativePath[0] === "blocked") throw new Error("blocked");
      return { status: "ok", data: relativePath.length ? [{ kind: "file", name: "README.md" }]
        : [{ kind: "directory", name: "blocked" }, { kind: "directory", name: "docs" },
          { kind: "unavailable", name: "linked" }, { kind: "file", name: "readme.MD" }] };
    });
    const result = await searchProject("project", "Readme", false, new AbortController().signal, vi.fn());
    expect(result.matches.map(item => item.parts)).toEqual([["readme.MD"], ["docs", "README.md"]]);
    expect(result).toMatchObject({ skipped: 1, failed: 1 });
    expect(search).not.toHaveBeenCalled();
  });

  it("分批查找文件内容，最后一个批次也可命中", async () => {
    vi.spyOn(commands, "listAiProjectFiles").mockResolvedValue({ status: "ok",
      data: Array.from({ length: 65 }, (_, i) => ({ kind: "file", name: i + ".ts" })) });
    const search = vi.spyOn(commands, "searchAiProjectFiles").mockImplementation(async (_, names) => ({
      status: "ok", data: names.includes("64.ts") ? [{ kind: "match", name: "64.ts", line: 2, excerpt: "needle" }] : [],
    }));
    const result = await searchProject("project", "needle", true, new AbortController().signal, vi.fn());
    expect(search.mock.calls.map(args => args[1].length)).toEqual([32, 32, 1]);
    expect(result.matches).toMatchObject([{ title: "64.ts", line: 2, excerpt: "needle" }]);
  });

  it("取消后不再读取下一个目录", async () => {
    const controller = new AbortController();
    const list = vi.spyOn(commands, "listAiProjectFiles").mockImplementation(async () => {
      controller.abort();
      return { status: "ok", data: [{ kind: "directory", name: "src" }] };
    });
    await expect(searchProject("p", "a", true, controller.signal, vi.fn())).rejects.toMatchObject({ name: "AbortError" });
    expect(list).toHaveBeenCalledTimes(1);
  });

  it("关闭或保存一个草稿不影响另一个同名文件", () => {
    const store = createDraftStore();
    const draft: FileDraft = { source: { kind: "project", projectId: "p", relativePath: ["test.ts"] },
      name: "test.ts", original: "", revision: "r1", content: "first", preview: false };
    store.forKey("a").update(draft);
    store.forKey("b").update({ ...draft, content: "second" });
    store.forKey("a").update(null);
    expect(store.dirty()).toBe(true);
    expect(store.forKey("b").get()?.content).toBe("second");
    store.clear();
    expect(store.dirty()).toBe(false);
  });
});
