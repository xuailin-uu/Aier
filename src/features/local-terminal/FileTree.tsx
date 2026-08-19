import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ChevronDown,
  ChevronRight,
  Copy,
  File,
  FilePlus2,
  Folder,
  FolderOpen,
  FolderPlus,
  FolderTree,
  LocateFixed,
  RefreshCw,
  RotateCcw,
  Scissors,
  TerminalSquare,
  Trash2,
} from "lucide-react";
import { ContextMenu } from "radix-ui";

import { commands } from "../../lib/ipc/bindings";
import type {
  DirectoryEntry,
  DirectoryScope,
  FileConflictStrategy,
  FileRecoveryEntry,
  FileOperationEvent,
  ShellCapabilities,
  ShellKind,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import { ConfirmDialog, TextPromptDialog } from "./TerminalDialogs";

type FlatEntry = DirectoryEntry & { depth: number; parentRef: string | null; root: boolean };
type PromptState =
  | { type: "createFile" | "createDirectory"; parentRef: string }
  | { type: "rename"; entry: FlatEntry }
  | null;
type ClipboardState = { refs: string[]; mode: "copy" | "cut" } | null;

type FileTreeProps = {
  scope: DirectoryScope;
  sessionId: string;
  shellKind: ShellKind;
  capabilities: ShellCapabilities;
  onOpenTerminal: (entry: DirectoryEntry) => void;
  onTaskEvent: (event: FileOperationEvent) => void;
};

export function FileTree({
  scope,
  sessionId,
  shellKind,
  capabilities,
  onOpenTerminal,
  onTaskEvent,
}: FileTreeProps) {
  const [children, setChildren] = useState<Map<string, DirectoryEntry[]>>(() => new Map());
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set([scope.rootRef]));
  const [loading, setLoading] = useState<Set<string>>(() => new Set());
  const [selectedRef, setSelectedRef] = useState(scope.rootRef);
  const [clipboard, setClipboard] = useState<ClipboardState>(null);
  const [prompt, setPrompt] = useState<PromptState>(null);
  const [deleteEntry, setDeleteEntry] = useState<FlatEntry | null>(null);
  const [replaceTarget, setReplaceTarget] = useState<FlatEntry | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [sessionRecoveries, setSessionRecoveries] = useState<FileRecoveryEntry[]>([]);
  const scrollRef = useRef<HTMLDivElement>(null);
  const queryClient = useQueryClient();
  const recoveriesQuery = useQuery({
    queryKey: ["file-recoveries"],
    queryFn: () => commandData(commands.listFileRecoveries()),
    enabled: scope.providerKind === "wsl",
    retry: false,
  });
  const recoveries = useMemo(() => {
    const byId = new Map<string, FileRecoveryEntry>();
    for (const recovery of recoveriesQuery.data ?? []) byId.set(recovery.id, recovery);
    for (const recovery of sessionRecoveries) byId.set(recovery.id, recovery);
    return [...byId.values()].sort((left, right) => right.createdAt.localeCompare(left.createdAt));
  }, [recoveriesQuery.data, sessionRecoveries]);

  const loadDirectory = useCallback(async (directoryRef: string) => {
    setLoading((current) => new Set(current).add(directoryRef));
    try {
      const entries = await commandData(commands.listDirectoryEntries({ directoryRef }));
      setChildren((current) => {
        const next = new Map(current);
        next.set(directoryRef, entries);
        return next;
      });
      setMessage(null);
    } catch (error) {
      setMessage(errorMessage(error));
    } finally {
      setLoading((current) => {
        const next = new Set(current);
        next.delete(directoryRef);
        return next;
      });
    }
  }, []);

  useEffect(() => {
    setChildren(new Map());
    setExpanded(new Set([scope.rootRef]));
    setSelectedRef(scope.rootRef);
    void loadDirectory(scope.rootRef);
  }, [loadDirectory, scope.id, scope.rootRef]);

  const rootEntry: FlatEntry = useMemo(
    () => ({
      entryRef: scope.rootRef,
      name: scope.displayPath,
      displayPath: scope.displayPath,
      isDirectory: true,
      isSymlink: false,
      sizeBytes: null,
      modifiedAt: null,
      depth: 0,
      parentRef: null,
      root: true,
    }),
    [scope.displayPath, scope.rootRef],
  );
  const flattened = useMemo(() => flattenTree(rootEntry, children, expanded), [children, expanded, rootEntry]);
  const virtualizer = useVirtualizer({
    count: flattened.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 30,
    overscan: 12,
    getItemKey: (index) => flattened[index]?.entryRef ?? index,
  });

  const toggle = (entry: FlatEntry) => {
    if (!entry.isDirectory || entry.isSymlink) return;
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(entry.entryRef)) next.delete(entry.entryRef);
      else next.add(entry.entryRef);
      return next;
    });
    if (!children.has(entry.entryRef)) void loadDirectory(entry.entryRef);
  };

  const refreshAll = useCallback(async () => {
    await Promise.all([...expanded].map((entryRef) => loadDirectory(entryRef)));
  }, [expanded, loadDirectory]);

  const mutate = useCallback(
    async (operation: () => Promise<unknown>) => {
      try {
        await operation();
        setMessage(null);
        await refreshAll();
      } catch (error) {
        setMessage(errorMessage(error));
      }
    },
    [refreshAll],
  );

  const runFileOperation = useCallback(
    async (
      operation: (
        channel: Channel<FileOperationEvent>,
      ) => ReturnType<typeof commands.copyEntries>,
    ) => {
      const channel = new Channel<FileOperationEvent>();
      channel.onmessage = onTaskEvent;
      const response = await commandData(operation(channel));
      return response.result;
    },
    [onTaskEvent],
  );

  const pasteInto = (target: FlatEntry, conflictStrategy: FileConflictStrategy) => {
    if (!clipboard || !target.isDirectory) return;
    void mutate(async () => {
      const request = {
        sourceRefs: clipboard.refs,
        targetDirectoryRef: target.entryRef,
        conflictStrategy,
      };
      if (clipboard.mode === "cut") {
        await runFileOperation((channel) => commands.moveEntries(request, channel));
        setClipboard(null);
      } else {
        await runFileOperation((channel) => commands.copyEntries(request, channel));
      }
    });
  };

  const restoreRecovery = (recoveryId: string) => {
    void mutate(async () => {
      await runFileOperation((channel) =>
        commands.restoreTrashedEntry({ recoveryId }, channel),
      );
      setSessionRecoveries((current) => current.filter((item) => item.id !== recoveryId));
      await queryClient.invalidateQueries({ queryKey: ["file-recoveries"] });
    });
  };

  const contextContent = (entry: FlatEntry) => (
    <ContextMenu.Portal>
      <ContextMenu.Content className="context-menu">
        {entry.isDirectory && (
          <>
            <MenuItem icon={<TerminalSquare size={14} />} onSelect={() => onOpenTerminal(entry)}>
              在此处打开终端
            </MenuItem>
            <MenuItem
              icon={<LocateFixed size={14} />}
              disabled={!scope.synchronized || !capabilities.cwdTracking || shellKind === "wslDefault"}
              onSelect={() =>
                void mutate(() =>
                  commandData(
                    commands.changeTerminalDirectory({ entryRef: entry.entryRef, sessionId }),
                  ),
                )
              }
            >
              设为当前目录
            </MenuItem>
            <ContextMenu.Separator />
            <MenuItem icon={<FilePlus2 size={14} />} onSelect={() => setPrompt({ type: "createFile", parentRef: entry.entryRef })}>
              新建文件
            </MenuItem>
            <MenuItem icon={<FolderPlus size={14} />} onSelect={() => setPrompt({ type: "createDirectory", parentRef: entry.entryRef })}>
              新建目录
            </MenuItem>
          </>
        )}
        {!entry.root && (
          <>
            <ContextMenu.Separator />
            <MenuItem onSelect={() => setPrompt({ type: "rename", entry })}>重命名</MenuItem>
            <MenuItem icon={<Copy size={14} />} onSelect={() => setClipboard({ refs: [entry.entryRef], mode: "copy" })}>
              复制
            </MenuItem>
            <MenuItem icon={<Scissors size={14} />} onSelect={() => setClipboard({ refs: [entry.entryRef], mode: "cut" })}>
              剪切
            </MenuItem>
          </>
        )}
        {entry.isDirectory && (
          <>
            <MenuItem disabled={!clipboard} onSelect={() => pasteInto(entry, "keepBoth")}>
              粘贴（冲突时保留两份）
            </MenuItem>
            <MenuItem disabled={!clipboard} onSelect={() => pasteInto(entry, "skip")}>
              粘贴（跳过冲突）
            </MenuItem>
            <MenuItem
              destructive
              disabled={!clipboard}
              onSelect={() => setReplaceTarget(entry)}
            >
              粘贴并替换冲突项…
            </MenuItem>
          </>
        )}
        <ContextMenu.Separator />
        <MenuItem onSelect={() => void navigator.clipboard.writeText(entry.displayPath)}>复制路径</MenuItem>
        <MenuItem
          icon={<FolderOpen size={14} />}
          onSelect={() => void mutate(() => commandData(commands.revealEntry({ entryRef: entry.entryRef })))}
        >
          在资源管理器中定位
        </MenuItem>
        {!entry.root && (
          <MenuItem destructive icon={<Trash2 size={14} />} onSelect={() => setDeleteEntry(entry)}>
            移到回收站
          </MenuItem>
        )}
      </ContextMenu.Content>
    </ContextMenu.Portal>
  );

  return (
    <aside className="file-tree" aria-label="终端目录文件树">
      <header className="file-tree__header">
        <div>
          <strong><FolderTree size={15} />文件</strong>
          <code title={scope.displayPath}>{scope.displayPath}</code>
        </div>
        <button className="icon-button" type="button" title="刷新" onClick={() => void refreshAll()}>
          <RefreshCw size={15} />
        </button>
        <button className="icon-button" type="button" title="新建文件" onClick={() => setPrompt({ type: "createFile", parentRef: scope.rootRef })}>
          <FilePlus2 size={15} />
        </button>
        <button className="icon-button" type="button" title="新建目录" onClick={() => setPrompt({ type: "createDirectory", parentRef: scope.rootRef })}>
          <FolderPlus size={15} />
        </button>
      </header>
      {!scope.synchronized && <div className="file-tree__notice">当前 Shell 为原始模式，文件树目录未自动同步</div>}
      {message && <div className="file-tree__error" role="status">{message}</div>}
      {clipboard && (
        <div className="file-tree__clipboard">
          {clipboard.mode === "cut" ? "已剪切" : "已复制"} {clipboard.refs.length} 个项目
          <button type="button" onClick={() => setClipboard(null)}>取消</button>
        </div>
      )}
      {scope.providerKind === "wsl" && recoveries.length > 0 && (
        <div className="file-tree__recovery">
          <span title={recoveries[0]?.displayPath}>
            WSL 恢复区 · {recoveries.length} 项
          </span>
          <button type="button" onClick={() => restoreRecovery(recoveries[0]!.id)}>
            <RotateCcw size={13} />恢复最近一项
          </button>
        </div>
      )}
      <div className="file-tree__scroll" ref={scrollRef}>
        <div className="file-tree__virtual" style={{ height: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((item) => {
            const entry = flattened[item.index];
            if (!entry) return null;
            const isExpanded = expanded.has(entry.entryRef);
            return (
              <ContextMenu.Root key={entry.entryRef}>
                <ContextMenu.Trigger asChild>
                  <div
                    className={selectedRef === entry.entryRef ? "file-row is-selected" : "file-row"}
                    role="treeitem"
                    aria-expanded={entry.isDirectory ? isExpanded : undefined}
                    draggable={!entry.root && !entry.isSymlink}
                    style={{
                      paddingLeft: `calc(var(--space-2) + ${entry.depth} * var(--space-4))`,
                      transform: `translateY(${item.start}px)`,
                    }}
                    onClick={() => {
                      setSelectedRef(entry.entryRef);
                      if (entry.isDirectory) toggle(entry);
                    }}
                    onDoubleClick={() => entry.isDirectory && onOpenTerminal(entry)}
                    onDragStart={(event) => {
                      event.dataTransfer.effectAllowed = "copyMove";
                      event.dataTransfer.setData("application/x-tools-entry-ref", entry.entryRef);
                    }}
                    onDragOver={(event) => {
                      if (entry.isDirectory) event.preventDefault();
                    }}
                    onDrop={(event) => {
                      if (!entry.isDirectory) return;
                      const sourceRef = event.dataTransfer.getData("application/x-tools-entry-ref");
                      if (!sourceRef || sourceRef === entry.entryRef) return;
                      event.preventDefault();
                      void mutate(() =>
                        runFileOperation((channel) =>
                          commands.moveEntries({
                            sourceRefs: [sourceRef],
                            targetDirectoryRef: entry.entryRef,
                            conflictStrategy: "keepBoth",
                          }, channel),
                        ),
                      );
                    }}
                  >
                    <span className="file-row__chevron">
                      {entry.isDirectory ? (
                        isExpanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />
                      ) : null}
                    </span>
                    {entry.isDirectory ? (
                      isExpanded ? <FolderOpen size={15} /> : <Folder size={15} />
                    ) : (
                      <File size={15} />
                    )}
                    <span title={entry.displayPath}>{entry.name}</span>
                    {loading.has(entry.entryRef) && <span className="file-row__loading">···</span>}
                  </div>
                </ContextMenu.Trigger>
                {contextContent(entry)}
              </ContextMenu.Root>
            );
          })}
        </div>
      </div>
      <TextPromptDialog
        open={prompt !== null}
        title={prompt?.type === "rename" ? "重命名" : prompt?.type === "createDirectory" ? "新建目录" : "新建文件"}
        label="名称"
        initialValue={prompt?.type === "rename" ? prompt.entry.name : ""}
        onOpenChange={(open) => !open && setPrompt(null)}
        onSubmit={(name) => {
          const action = prompt;
          setPrompt(null);
          if (!action) return;
          void mutate(() => {
            if (action.type === "rename") {
              return commandData(commands.renameEntry({ entryRef: action.entry.entryRef, newName: name }));
            }
            const request = { parentRef: action.parentRef, name };
            return action.type === "createDirectory"
              ? commandData(commands.createDirectory(request))
              : commandData(commands.createFile(request));
          });
        }}
      />
      <ConfirmDialog
        open={deleteEntry !== null}
        title="删除项目"
        description={
          scope.providerKind === "windows"
            ? `“${deleteEntry?.name ?? ""}”将移入 Windows 回收站。`
            : `“${deleteEntry?.name ?? ""}”将移入 WSL 应用恢复区。`
        }
        onOpenChange={(open) => !open && setDeleteEntry(null)}
        onConfirm={() => {
          const entry = deleteEntry;
          setDeleteEntry(null);
          if (entry) {
            void mutate(async () => {
              const result = await commandData(
                commands.trashEntries({ entryRefs: [entry.entryRef] }),
              );
              if (result.recoveryIds.length > 0) {
                const createdAt = new Date().toISOString();
                setSessionRecoveries((current) => [
                  ...result.recoveryIds.map((id) => ({
                    id,
                    providerKind: "wsl" as const,
                    displayPath: entry.displayPath,
                    createdAt,
                  })),
                  ...current,
                ]);
                await queryClient.invalidateQueries({ queryKey: ["file-recoveries"] });
              }
            });
          }
        }}
      />
      <ConfirmDialog
        open={replaceTarget !== null}
        title="替换冲突项目"
        description="目标目录中的同名文件或目录会被明确替换；此操作不会静默发生。"
        confirmLabel="确认替换"
        onOpenChange={(open) => !open && setReplaceTarget(null)}
        onConfirm={() => {
          const target = replaceTarget;
          setReplaceTarget(null);
          if (target) pasteInto(target, "replace");
        }}
      />
    </aside>
  );
}

function flattenTree(
  root: FlatEntry,
  children: Map<string, DirectoryEntry[]>,
  expanded: Set<string>,
): FlatEntry[] {
  const output: FlatEntry[] = [];
  const visit = (entry: FlatEntry) => {
    output.push(entry);
    if (!entry.isDirectory || !expanded.has(entry.entryRef)) return;
    for (const child of children.get(entry.entryRef) ?? []) {
      visit({ ...child, depth: entry.depth + 1, parentRef: entry.entryRef, root: false });
    }
  };
  visit(root);
  return output;
}

function MenuItem({
  children,
  icon,
  destructive = false,
  disabled = false,
  onSelect,
}: {
  children: ReactNode;
  icon?: ReactNode;
  destructive?: boolean;
  disabled?: boolean;
  onSelect: () => void;
}) {
  return (
    <ContextMenu.Item
      className={destructive ? "context-menu__item is-destructive" : "context-menu__item"}
      disabled={disabled}
      onSelect={onSelect}
    >
      {icon}<span>{children}</span>
    </ContextMenu.Item>
  );
}
