import { useTerminalVisibility } from "./use-terminal-visibility";
import { useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { usePanelRef } from "react-resizable-panels";
import { PanelLeftOpen } from "lucide-react";
import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import {
  ConfirmDialog,
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  severeToastClassName,
  showSaveSuccessToast,
} from "../../components/ui";
import { commands, type ShellProfile, type TerminalAsset, type TerminalAssetInput, type TerminalAssetLibrary, type TerminalAssetMutation } from "../../lib/ipc/bindings";
import { AssetEditor, type AssetEditorRequest } from "./AssetEditor";
import { AssetSidebar, AssetTable, useAssetColumns, type AssetActions } from "./AssetViews";
import { assetDescendants, assetKindLabels, canMoveAsset, type AssetKind } from "./asset-model";
import { AppCommandError, commandData, errorMessage } from "./ipc";
import "./terminal-assets.css";

const queryKey = ["terminal-assets"] as const;
const emptyAssets: TerminalAsset[] = [];
const assetRevisionKey = (assets: readonly TerminalAsset[]) => assets
  .map((asset) => `${asset.id}:${asset.updatedAt}`)
  .sort()
  .join("|");

export function TerminalAssets({ profiles, listVisible, onShowList, onOpenAsset, children }: {
  profiles: ShellProfile[]; listVisible: boolean; onShowList: () => void;
  onOpenAsset: (asset: TerminalAsset) => string | null; children: (list: ReactNode, assets: TerminalAsset[]) => ReactNode;
}) {
  const queryClient = useQueryClient();
  const showing = useTerminalVisibility();
  const query = useQuery({ queryKey, enabled: showing, queryFn: () => commandData(commands.listTerminalAssets()), retry: false });
  const sidebar = usePanelRef();
  const [collapsed, setCollapsed] = useState(false);
  const assets = query.data?.assets ?? emptyAssets;
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [directoryId, setDirectoryId] = useState<string | null>(null);
  const [editor, setEditor] = useState<AssetEditorRequest | null>(null);
  const [deleting, setDeleting] = useState<TerminalAsset | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const targets = useStatusBarTargets("/terminal/local", listVisible && showing);
  const busyRef = useRef(false);
  const editorRevisionRef = useRef<number | undefined>(undefined);
  const editorAssetsRef = useRef("");
  const deleteRevisionRef = useRef<number | undefined>(undefined);
  const [mutationPending, setMutationPending] = useState(false);
  useWorkspaceTabLease("/terminal/local", !!editor || !!deleting);
  useWorkspaceLease("/terminal/local", mutationPending, "pending");
  const onLibraryChange = (data: TerminalAssetLibrary) => {
    // A successful key mutation already passed the shared revision barrier, so
    // its returned revision is the safe base for this still-open asset editor.
    editorRevisionRef.current = data.revision;
    queryClient.setQueryData(queryKey, data);
  };
  useEffect(() => {
    if (!query.data) return;
    if (selectedId && !assets.some((asset) => asset.id === selectedId)) setSelectedId(null);
    if (directoryId && !assets.some((asset) => asset.id === directoryId && asset.input.target.kind === "directory")) setDirectoryId(null);
  }, [assets, directoryId, query.data, selectedId]);
  const run = async (operation: TerminalAssetMutation, expectedRevision = query.data?.revision, password?: string, editorAssetsKey?: string) => {
    if (busyRef.current) return null;
    busyRef.current = true; setMutationPending(true); setMessage(null);
    try {
      if (expectedRevision === undefined) throw new Error("请先读取资产列表，再保存更改");
      await queryClient.cancelQueries({ queryKey });
      let revision = expectedRevision;
      let retried = false;
      let result: TerminalAssetLibrary;
      while (true) {
        try {
          result = await commandData(commands.mutateTerminalAsset({ expectedRevision: revision, mutation: operation, password: password ?? null }));
          break;
        } catch (error) {
          const conflict = error instanceof AppCommandError && error.detail.code === "terminal.assets_conflict";
          if (!conflict || retried || editorAssetsKey === undefined) throw error;
          const latest = await commandData(commands.listTerminalAssets());
          queryClient.setQueryData(queryKey, latest);
          if (assetRevisionKey(latest.assets) !== editorAssetsKey) throw error;
          revision = latest.revision;
          editorRevisionRef.current = revision;
          retried = true;
        }
      }
      queryClient.setQueryData(queryKey, result);
      return result;
    }
    catch (error) {
      const conflict = error instanceof AppCommandError && error.detail.code === "terminal.assets_conflict";
      if (conflict) {
        toast.warning("资产已发生变化", {
          description: "资产列表已自动刷新，请检查后重试。",
          className: severeToastClassName,
        });
        void query.refetch();
      } else {
        setMessage(errorMessage(error));
      }
      if (!editor && !deleting) onShowList();
      return null;
    }
    finally { busyRef.current = false; setMutationPending(false); }
  };
  const selected = assets.find((asset) => asset.id === selectedId);
  const onCreate = (kind: AssetKind, parentId?: string | null) => {
    setMessage(null);
    editorRevisionRef.current = query.data?.revision;
    editorAssetsRef.current = assetRevisionKey(assets);
    const targetParentId = parentId !== undefined ? parentId : selected?.input.target.kind === "directory" ? selected.id : directoryId;
    setEditor({ kind, parentId: targetParentId });
  };
  const onEdit = (asset: TerminalAsset, renameOnly = false) => {
    editorRevisionRef.current = query.data?.revision;
    editorAssetsRef.current = assetRevisionKey(assets);
    setMessage(null); setEditor({ kind: asset.input.target.kind, parentId: asset.input.parentId, asset, renameOnly });
  };
  const onOpen = (asset: TerminalAsset) => {
    setSelectedId(asset.id);
    if (asset.input.target.kind === "directory") { setDirectoryId(asset.id); onShowList(); }
    else { const error = onOpenAsset(asset); if (error) { setMessage(error); onShowList(); } }
  };
  const onMove = async (asset: TerminalAsset, parentId: string | null) => {
    if (!canMoveAsset(assets, asset.id, parentId)) return false;
    const result = await run({ type: "update", id: asset.id, input: { ...asset.input, parentId } });
    if (!result) return false;
    setSelectedId(asset.id);
    return true;
  };
  const onSave = async (input: TerminalAssetInput, password?: string) => {
    if (!editor) return;
    const operation: TerminalAssetMutation = editor.asset ? editor.renameOnly ? { type: "rename", id: editor.asset.id, name: input.name } : { type: "update", id: editor.asset.id, input } : { type: "create", input };
    const result = await run(operation, editorRevisionRef.current, password, editorAssetsRef.current);
    if (!result) return;
    const saved = editor.asset ? result.assets.find((asset) => asset.id === editor.asset?.id) : result.assets.find((asset) => !assets.some((old) => old.id === asset.id));
    if (saved) { setSelectedId(saved.id); setDirectoryId(saved.input.parentId); }
    showSaveSuccessToast("资产已保存成功");
    setEditor(null);
  };
  const actions: AssetActions = {
    pending: mutationPending || !query.data,
    onOpen, onEdit, onMove,
    onRefresh: () => { setMessage(null); void query.refetch(); },
    onDelete: (asset) => { setMessage(null); deleteRevisionRef.current = query.data?.revision; setDeleting(asset); },
    onClone: (asset) => { void run({ type: "clone", id: asset.id }).then((result) => {
      const clone = result?.assets.find((item) => item.input.parentId === asset.input.parentId && !assets.some((old) => old.id === item.id));
      if (clone) setSelectedId(clone.id);
    }); },
  };
  const onSelect = (asset: TerminalAsset) => setSelectedId(asset.id);
  const preferences = useAssetColumns();
  const list = <AssetTable preferences={preferences} assets={assets} directoryId={directoryId} selectedId={selectedId} onSelect={onSelect} onDirectory={(id) => { setDirectoryId(id); setSelectedId(id); }} onCreate={onCreate} actions={actions} error={message ?? (query.isError ? errorMessage(query.error) : null)} loading={query.isFetching} />;
  return <div className="terminal-assets-workspace split-pane-page terminal-scroll-surface">
    <ResizablePanelGroup orientation="horizontal" onLayoutChanged={() => setCollapsed(sidebar.current?.isCollapsed() ?? false)}>
      <ResizablePanel id="terminal-assets" panelRef={sidebar} collapsible collapsedSize="3rem" defaultSize="18rem" minSize="14rem" maxSize="45%" groupResizeBehavior="preserve-pixel-size">
        {collapsed && <div className="terminal-asset-sidebar">
          <button className="icon-button" type="button" title="展开终端资产" aria-label="展开终端资产" onClick={() => sidebar.current?.expand()}><PanelLeftOpen size={16} /></button>
        </div>}
        <div hidden={collapsed} className="h-full">
          <AssetSidebar onCollapse={() => sidebar.current?.collapse()} assets={assets} selectedId={selectedId} onSelect={(asset) => { onSelect(asset); if (asset.input.target.kind === "directory") { setDirectoryId(asset.id); onShowList(); } }} onCreate={onCreate} onRoot={() => { setDirectoryId(null); setSelectedId(null); onShowList(); }} actions={actions} />
        </div>
      </ResizablePanel>
      <ResizableHandle aria-label="调整终端资产侧栏宽度" />
      <ResizablePanel id="terminal-content" minSize="400px">{children(list, assets)}</ResizablePanel>
    </ResizablePanelGroup>
    {editor && query.data && <AssetEditor key={`${editor.asset?.id ?? "new"}-${editor.kind}-${Boolean(editor.renameOnly)}`} request={editor} profiles={profiles} library={query.data} onLibraryChange={onLibraryChange} pending={mutationPending} error={message} onClose={() => { setEditor(null); setMessage(null); }} onSave={onSave} />}
    <ConfirmDialog open={Boolean(deleting)} contentClassName="terminal-dialog" title={`删除“${deleting?.input.name ?? ""}”？`} description={<>{deleting?.input.target.kind === "directory" ? `将删除此目录及其中 ${assetDescendants(assets, deleting.id).size - 1} 个子项。` : "将删除此资产配置。"}此操作无法撤销，已打开的终端会话不受影响。{message && <span className="terminal-asset-error" role="alert">{message}</span>}</>} pending={mutationPending} onOpenChange={(open) => !open && setDeleting(null)} onConfirm={async () => { if (deleting && await run({ type: "delete", id: deleting.id }, deleteRevisionRef.current)) setDeleting(null); }} />
    {targets && createPortal(<span>{assets.length} 个资产{selected ? ` · 已选择 ${selected.input.name}` : ""}</span>, targets.left)}
    {targets && selected && createPortal(<span>{assetKindLabels[selected.input.target.kind]}{selected.input.target.kind === "ssh" ? " · 尚未连接" : ""}</span>, targets.right)}
  </div>;
}
