import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { DirectoryEntry } from "../../lib/ipc/bindings";
import { EntryContextMenu } from "./EntryContextMenu";

// Render both portal levels in place so SSR can inspect the closed menu's contents.
vi.mock("../../components/ui", () => {
  const surface = ({ children }: { children: ReactNode }) => <>{children}</>;
  return {
    ContextMenu: surface,
    ContextMenuTrigger: surface,
    ContextMenuContent: surface,
    ContextMenuSeparator: () => <hr />,
    ContextMenuItem: (props: { children: ReactNode; "aria-label"?: string; variant?: string; disabled?: boolean }) => (
      <button aria-label={props["aria-label"]} data-variant={props.variant} disabled={props.disabled}>
        {props.children}
      </button>
    ),
    ContextMenuSub: surface,
    ContextMenuSubTrigger: surface,
    ContextMenuSubContent: surface,
  };
});

function menu(isDirectory: boolean, name = "示例", isSymlink = false) {
  const entry: DirectoryEntry = {
    entryRef: "target",
    name,
    displayPath: "D:\\项目\\示例",
    isDirectory,
    isHidden: false,
    isSymlink,
    sizeBytes: null,
    modifiedAt: null,
    permissions: null,
    userId: null,
    groupId: null,
  };
  const noop = () => {};
  return renderToStaticMarkup(
    <EntryContextMenu
      entry={entry}
      clipboardAvailable={false}
      pinned={false}
      onSelect={noop}
      onCopy={noop}
      onCut={noop}
      onPaste={noop}
      onRename={noop}
      onDelete={noop}
      onCreate={noop}
      onPin={noop}
      onReveal={noop}
      onAction={noop}
      onSearch={noop}
      onSystemMenu={noop}
    >
      <span />
    </EntryContextMenu>,
  ).replace(/<svg\b[^>]*>[\s\S]*?<\/svg>/g, "");
}

describe("file and folder context menus", () => {
  it.each(["zip", "RAR", "7z", "tar.gz", "tar.bz2", "tar.xz", "tgz"])("extracts %s into a named or chosen folder", (suffix) => {
    const file = menu(false, "项目.v2." + suffix);
    expect(file).toContain("解压");
    expect(file).toContain("<span>项目.v2</span>");
    expect(file).toContain("其他路径");
    expect(menu(true, "项目." + suffix)).not.toContain("解压");
    expect(menu(false, "项目.zip", true)).not.toContain("解压");
    expect(menu(false, "项目.zip.txt")).not.toContain("解压");
  });

  it.each([true, false])("keeps a single neutral trash icon and a separate permanent action (folder=%s)", (folder) => {
    const html = menu(folder);
    const tools = html.split("<hr")[0] ?? "";
    expect(tools.match(/aria-label="删除"/g)).toHaveLength(1);
    expect(tools).toContain('aria-label="重命名"');
    expect(tools).not.toContain("destructive");
    expect(tools.replace(/<[^>]+>/g, "")).toBe("");
    expect(html).not.toMatch(/移[入到]回收站/);
    expect(html).toContain('data-variant="destructive">永久删除');
    expect(html).toContain("更多选项");
  });

  it("offers folder actions separately and both path styles on files and folders", () => {
    const folder = menu(true);
    const file = menu(false);
    for (const text of [
      "新建文件夹",
      "在此文件夹中搜索",
      "添加到收藏夹",
      "命令提示符",
      "Windows PowerShell(I)",
      "WSL",
      "zip",
      "rar",
      "tar",
    ]) {
      expect(folder).toContain(text);
      expect(file).not.toContain(text);
    }
    for (const html of [file, folder]) {
      for (const path of ["D:\\项目\\示例", "D:\\项目</span>", "D:/项目/示例", "D:/项目</span>", "D:/</span>"])
        expect(html).toContain(path);
    }
    expect(file.match(/复制路径/g)).toHaveLength(1);
    expect(file.match(/正斜杠路径/g)).toHaveLength(1);
    expect(file).toContain("打开于File Explorer");
  });
});
