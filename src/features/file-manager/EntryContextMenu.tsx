import { useRef, type KeyboardEvent, type ReactNode } from "react";
import {
  Archive,
  ArchiveRestore,
  ChevronRight,
  ClipboardPaste,
  Copy,
  Ellipsis,
  FilePlus2,
  FolderOpen,
  FolderPlus,
  Link,
  Pencil,
  Pin,
  PinOff,
  Plus,
  Search,
  Scissors,
  SquareTerminal,
  Terminal,
  Trash2,
  XCircle,
} from "lucide-react";
import { toast } from "sonner";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "../../components/ui";
import type { DirectoryEntry, FileEntryAction } from "../../lib/ipc/bindings";
import { copyPathLevels, slashPath } from "./entry-selection";

export type EntryMenuActions = {
  clipboardAvailable: boolean;
  onPin?: ((entry: DirectoryEntry) => void) | undefined;
  onCopy: (entry: DirectoryEntry) => void;
  onCut: (entry: DirectoryEntry) => void;
  onPaste: (ref: string) => void;
  onRename: (entry: DirectoryEntry) => void;
  onDelete: (entry: DirectoryEntry, permanent: boolean) => void;
  onReveal: (entry: DirectoryEntry) => void;
  onCreate: (ref: string, kind: "file" | "folder") => void;
  onSearch: (entry: DirectoryEntry) => void;
  onAction: (entry: DirectoryEntry, action: Exclude<FileEntryAction, { action: "deletePermanently" }>) => void;
  onSystemMenu: (entry: DirectoryEntry) => void;
};

const terminals = [
  ["cmd", "命令提示符", SquareTerminal],
  ["windowsPowerShell", "Windows PowerShell(I)", Terminal],
  ["wslDefault", "WSL", SquareTerminal],
] as const;

async function copyPath(path: string) {
  try {
    await navigator.clipboard.writeText(path);
    toast.success("已复制路径");
  } catch {
    toast.error("无法写入剪贴板");
  }
}

function moveAcrossIcons(event: KeyboardEvent<HTMLDivElement>) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("[role=menuitem]:not([data-disabled])"));
  const index = buttons.indexOf(event.target as HTMLElement);
  if (index < 0) return;
  event.preventDefault();
  event.stopPropagation();
  buttons[(index + (event.key === "ArrowLeft" ? -1 : 1) + buttons.length) % buttons.length]?.focus();
}

type Props = EntryMenuActions & {
  entry: DirectoryEntry;
  children: ReactNode;
  pinned: boolean;
  selectedEntries?: DirectoryEntry[];
  onSelect: () => void | boolean;
};

export function EntryContextMenu({
  entry,
  children,
  clipboardAvailable,
  pinned,
  selectedEntries = [],
  onPin,
  onSelect,
  onCopy,
  onCut,
  onPaste,
  onRename,
  onDelete,
  onReveal,
  onCreate,
  onSearch,
  onAction,
  onSystemMenu,
}: Props) {
  const afterClose = useRef<(() => void) | null>(null);
  const multi = selectedEntries.length > 1;
  const folder = !multi && entry.isDirectory && !entry.isSymlink;
  const disabled = entry.isSymlink || selectedEntries.some((item) => item.isSymlink);
  const path = entry.displayPath;
  const archiveName = !multi && !disabled && !folder
    ? entry.name.match(/^(.+?)\.(?:tar\.(?:gz|bz2|xz)|zip|rar|7z|tar|tgz|gz|bz2|xz)$/i)?.[1]
    : undefined;
  const levels = multi ? [] : copyPathLevels(path);
  const pathItems = (values: string[]) => values.map((value) => (
    <ContextMenuItem key={value} title={value} onSelect={() => void copyPath(value)}>
      <span>{value}</span>
    </ContextMenuItem>
  ));

  return (
    <ContextMenu>
      <ContextMenuTrigger
        asChild
        onContextMenu={(event) => {
          // Avoid opening a second focus trap over the unsaved changes dialog.
          if (onSelect() === false) event.preventDefault();
        }}
      >
        {children}
      </ContextMenuTrigger>
      <ContextMenuContent
        className="file-manager-scroll-surface fm-entry-menu"
        onCloseAutoFocus={(event) => {
          // Hand over focus only after Radix releases the menu's focus scope.
          const next = afterClose.current;
          if (!next) return;
          afterClose.current = null;
          event.preventDefault();
          next();
        }}
      >
        <div className="fm-entry-tools" role="group" aria-label="快捷操作" onKeyDown={moveAcrossIcons}>
          {folder && (
            <ContextMenuItem
              aria-label="新建文件夹"
              title="新建文件夹"
              onSelect={() => onCreate(entry.entryRef, "folder")}
            >
              <FolderPlus />
            </ContextMenuItem>
          )}
          <ContextMenuItem aria-label="剪切" title="剪切 (Ctrl+X)" disabled={disabled} onSelect={() => onCut(entry)}>
            <Scissors />
          </ContextMenuItem>
          <ContextMenuItem aria-label="复制" title="复制 (Ctrl+C)" disabled={disabled} onSelect={() => onCopy(entry)}>
            <Copy />
          </ContextMenuItem>
          {folder && (
            <ContextMenuItem
              aria-label="粘贴到此处"
              title="粘贴到此处"
              disabled={!clipboardAvailable}
              onSelect={() => onPaste(entry.entryRef)}
            >
              <ClipboardPaste />
            </ContextMenuItem>
          )}
          <ContextMenuItem
            aria-label="重命名"
            title="重命名 (F2)"
            disabled={disabled || multi}
            onSelect={() => onRename(entry)}
          >
            <Pencil />
          </ContextMenuItem>
          <ContextMenuItem
            aria-label="删除"
            title="删除，移到回收站 (Delete)"
            disabled={disabled}
            onSelect={() => onDelete(entry, false)}
          >
            <Trash2 />
          </ContextMenuItem>
        </div>
        <ContextMenuSeparator />
        {folder && (
          <>
            <ContextMenuSub>
              <ContextMenuSubTrigger>
                <Plus />
                新建
              </ContextMenuSubTrigger>
              <ContextMenuSubContent className="file-manager-scroll-surface fm-entry-submenu">
                <ContextMenuItem onSelect={() => onCreate(entry.entryRef, "file")}>
                  <FilePlus2 />
                  新建文件
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => onCreate(entry.entryRef, "folder")}>
                  <FolderPlus />
                  新建文件夹
                </ContextMenuItem>
              </ContextMenuSubContent>
            </ContextMenuSub>
            <ContextMenuItem
              onSelect={() => {
                afterClose.current = () => onSearch(entry);
              }}
            >
              <Search />
              在此文件夹中搜索
            </ContextMenuItem>
            {onPin && (
              <ContextMenuItem onSelect={() => onPin(entry)}>
                {pinned ? <PinOff /> : <Pin />}
                {pinned ? "取消收藏" : "添加到收藏夹"}
              </ContextMenuItem>
            )}
            <ContextMenuSub>
              <ContextMenuSubTrigger>
                <SquareTerminal />
                在终端中打开
              </ContextMenuSubTrigger>
              <ContextMenuSubContent className="file-manager-scroll-surface fm-entry-submenu">
                {terminals.map(([shell, label, Icon]) => (
                  <ContextMenuItem key={shell} onSelect={() => onAction(entry, { action: "openTerminal", shell })}>
                    <Icon />
                    {label}
                  </ContextMenuItem>
                ))}
              </ContextMenuSubContent>
            </ContextMenuSub>
            <ContextMenuSub>
              <ContextMenuSubTrigger title={"压缩为“" + entry.name + ".*”"}>
                <Archive />
                <span className="fm-entry-archive">压缩为“{entry.name}.”</span>
              </ContextMenuSubTrigger>
              <ContextMenuSubContent className="file-manager-scroll-surface fm-entry-submenu">
                {(["zip", "rar", "tar"] as const).map((format) => (
                  <ContextMenuItem
                    key={format}
                    title={entry.name + "." + format}
                    onSelect={() => onAction(entry, { action: "archive", format })}
                  >
                    <Archive />
                    {format}
                  </ContextMenuItem>
                ))}
              </ContextMenuSubContent>
            </ContextMenuSub>
          </>
        )}
        {archiveName && (
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <ArchiveRestore />
              解压
            </ContextMenuSubTrigger>
            <ContextMenuSubContent className="file-manager-scroll-surface fm-entry-submenu fm-entry-paths">
              <ContextMenuItem title={archiveName} onSelect={() => onAction(entry, { action: "extract", chooseDirectory: false })}>
                <FolderOpen />
                <span>{archiveName}</span>
              </ContextMenuItem>
              <ContextMenuItem onSelect={() => onAction(entry, { action: "extract", chooseDirectory: true })}>
                <FolderPlus />
                其他路径
              </ContextMenuItem>
            </ContextMenuSubContent>
          </ContextMenuSub>
        )}
        {!multi ? (
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <Link />
              复制路径
            </ContextMenuSubTrigger>
            <ContextMenuSubContent className="file-manager-scroll-surface fm-entry-submenu fm-entry-paths">
              {pathItems(levels)}
              {levels.some((value) => slashPath(value) !== value) && (
                <ContextMenuSub>
                  <ContextMenuSubTrigger>
                    {slashPath(path).startsWith("/") ? "Linux 路径" : "正斜杠路径（/）"}
                  </ContextMenuSubTrigger>
                  <ContextMenuSubContent className="file-manager-scroll-surface fm-entry-submenu fm-entry-paths">
                    {pathItems(levels.map(slashPath))}
                  </ContextMenuSubContent>
                </ContextMenuSub>
              )}
            </ContextMenuSubContent>
          </ContextMenuSub>
        ) : (
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <Link />
              复制路径（{selectedEntries.length} 项）
            </ContextMenuSubTrigger>
            <ContextMenuSubContent className="file-manager-scroll-surface fm-entry-submenu">
              <ContextMenuItem
                onSelect={() => void copyPath(selectedEntries.map((item) => item.displayPath).join("\n"))}
              >
                Windows 路径
              </ContextMenuItem>
              <ContextMenuItem
                onSelect={() => void copyPath(selectedEntries.map((item) => slashPath(item.displayPath)).join("\n"))}
              >
                正斜杠路径（/）
              </ContextMenuItem>
            </ContextMenuSubContent>
          </ContextMenuSub>
        )}
        {!multi && (
          <>
            <ContextMenuItem disabled={disabled} onSelect={() => onReveal(entry)}>
              <FolderOpen />打开于File Explorer
            </ContextMenuItem>
            <ContextMenuSeparator />
            <ContextMenuItem variant="destructive" disabled={disabled} onSelect={() => onDelete(entry, true)}>
              <XCircle />
              永久删除
            </ContextMenuItem>
            <ContextMenuSeparator />
            <ContextMenuItem
              disabled={disabled}
              aria-haspopup="menu"
              onPointerEnter={(event) => {
                if (!disabled && event.pointerType === "mouse") event.currentTarget.click();
              }}
              onSelect={() => {
                afterClose.current = () => onSystemMenu(entry);
              }}
              onKeyDown={(event) => {
                if (event.key === "ArrowRight") {
                  event.preventDefault();
                  event.currentTarget.click();
                }
              }}
            >
              <Ellipsis />
              更多选项
              <ChevronRight className="ml-auto" />
            </ContextMenuItem>
          </>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}
