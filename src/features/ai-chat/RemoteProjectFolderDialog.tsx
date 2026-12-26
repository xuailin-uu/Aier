import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowUp, Folder, LoaderCircle, RefreshCw } from "lucide-react";
import { Dialog } from "radix-ui";
import { useEffect, useId, useRef, useState, type RefObject } from "react";

import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { TreeIcon, TreeLabel, TreeNode, TreeNodeTrigger, TreeProvider, TreeView } from "../../components/ui/Tree";
import { commands } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";

export function RemoteProjectFolderDialog({ assetId, initialDirectory, onChoose, onClose }: {
  assetId: string;
  initialDirectory: string | null;
  onChoose: (directory: string) => void;
  onClose: () => void;
}) {
  const [directory, setDirectory] = useState(initialDirectory);
  const [draft, setDraft] = useState<string | null>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const restoreTreeFocus = useRef(false);
  const chooseButton = useRef<HTMLButtonElement>(null);
  const listing = useQuery({
    queryKey: ["ai-chat", "remote-folder", assetId, directory],
    queryFn: () => commandData(commands.listAiRemoteProjectDirectories({ assetId, directory })),
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    networkMode: "always",
  });
  const loading = listing.isFetching;
  const current = listing.data?.directory ?? directory ?? "";
  const path = draft ?? current;
  const entries = listing.data?.entries ?? [];
  useEffect(() => {
    if (loading || !restoreTreeFocus.current) return;
    restoreTreeFocus.current = false;
    (viewport.current ?? chooseButton.current)?.focus();
  }, [loading]);
  function navigate(next: string | null) {
    if (loading) return;
    restoreTreeFocus.current = document.activeElement === viewport.current;
    setDraft(null);
    if (next === directory) void listing.refetch();
    else setDirectory(next);
  }
  function enter(name: string) {
    navigate(current.replace(/\/$/, "") + "/" + name);
  }
  const parent = current.replace(/\/[^/]+\/?$/, "") || "/";
  const canChoose = !loading && !listing.isError && listing.data?.directory === path;
  return (
    <Dialog.Root open onOpenChange={open => { if (!open) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content ai-remote-folder">
          <div className="dialog-heading">
            <Dialog.Title>选择项目文件夹</Dialog.Title>
            <DialogCloseButton aria-label="关闭" />
          </div>
          <Dialog.Description className="sr-only">选择文件夹进入，或输入远程绝对路径后按回车。</Dialog.Description>
          <form className="ai-remote-folder__path" onSubmit={event => {
            event.preventDefault();
            if (path.startsWith("/")) navigate(path);
          }}>
            <button type="button" className="icon-button" title="上一级" aria-label="上一级"
              disabled={loading || !current || current === "/"} onClick={() => navigate(parent)}>
              <ArrowUp size={17} aria-hidden="true" />
            </button>
            <input aria-label="远程目录路径" autoComplete="off" spellCheck={false} readOnly={loading}
              value={path} onChange={event => setDraft(event.target.value)}
              placeholder={loading ? "正在连接…" : "输入绝对路径，按回车进入"} />
            <button type="button" className="icon-button" title="刷新" aria-label="刷新"
              disabled={loading} onClick={() => navigate(current || null)}>
              <RefreshCw size={15} aria-hidden="true" />
            </button>
          </form>
          <div className="ai-remote-folder__list" aria-busy={loading}>
            {loading ? (
              <div role="status"><LoaderCircle size={16} className="is-spinning" />{directory ? "正在读取目录…" : "正在测试连接并读取目录…"}</div>
            ) : listing.isError ? (
              <div role="alert">{errorMessage(listing.error)}
                <button type="button" className="button button--secondary" onClick={() => navigate(directory)}>重试</button>
              </div>
            ) : entries.length === 0 ? <div role="status">没有子文件夹</div> : (
              <FolderRows key={current} entries={entries} viewport={viewport} enter={enter}
                onBack={() => { if (current !== "/") navigate(parent); }} />
            )}
          </div>
          {draft !== null && draft !== current && <p role="status" className="ai-remote-folder__hint">
            {path.startsWith("/") ? "按回车进入此路径" : "请输入以 / 开头的绝对路径"}
          </p>}
          <div className="dialog-actions">
            <Dialog.Close className="button button--secondary" type="button">取消</Dialog.Close>
            <button ref={chooseButton} className="button button--primary" type="button" disabled={!canChoose}
              onClick={() => onChoose(current)}>使用此文件夹</button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

// A new directory gets a fresh virtualizer, including after an empty or failed listing.
function FolderRows({ entries, viewport, enter, onBack }: {
  entries: string[];
  viewport: RefObject<HTMLDivElement | null>;
  enter: (name: string) => void;
  onBack: () => void;
}) {
  const rowId = useId();
  const [cursor, setCursor] = useState(0);
  const virtual = useVirtualizer({
    count: entries.length,
    getScrollElement: () => viewport.current,
    estimateSize: () => 32,
    overscan: 6,
    useFlushSync: false,
  });
  return (
    <div ref={viewport} className="ai-remote-folder__viewport" role="tree" tabIndex={0}
      aria-label="远程子文件夹" aria-activedescendant={rowId + cursor}
      onKeyDown={event => {
        const key = event.key;
        if (!["ArrowUp", "ArrowDown", "Home", "End", "Enter", "ArrowRight", "ArrowLeft"].includes(key)) return;
        event.preventDefault();
        if (key === "ArrowLeft") { onBack(); return; }
        if (key === "Enter" || key === "ArrowRight") {
          const name = entries[cursor];
          if (name) enter(name);
          return;
        }
        const next = key === "Home" ? 0 : key === "End" ? entries.length - 1
          : Math.max(0, Math.min(entries.length - 1, cursor + (key === "ArrowDown" ? 1 : -1)));
        setCursor(next);
        virtual.scrollToIndex(next, { align: "auto" });
      }}>
      <TreeProvider expandedIds={new Set()} onToggle={() => undefined} selectable={false} showLines={false}>
        <TreeView style={{ height: virtual.getTotalSize(), position: "relative" }}>
          {virtual.getVirtualItems().map(row => {
            const name = entries[row.index]!;
            return <TreeNode key={name} nodeId={name}
              style={{ position: "absolute", width: "100%", transform: "translateY(" + row.start + "px)" }}>
              <TreeNodeTrigger id={rowId + row.index} role="treeitem" title={name}
                className="ai-remote-folder__row" data-cursor={cursor === row.index}
                onClick={() => enter(name)}>
                <TreeIcon icon={<Folder size={16} aria-hidden="true" />} />
                <TreeLabel>{name}</TreeLabel>
              </TreeNodeTrigger>
            </TreeNode>;
          })}
        </TreeView>
      </TreeProvider>
    </div>
  );
}
