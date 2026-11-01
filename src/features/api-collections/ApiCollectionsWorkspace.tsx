import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useQueryClient } from "@tanstack/react-query";
import { Tabs } from "radix-ui";
import { FolderTree, Save, X } from "lucide-react";
import { toast } from "sonner";
import { ConfirmDialog, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, TextEntryDialog, showSaveSuccessToast } from "../../components/ui";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { commands, type CollectionHttpMethod, type CollectionNode, type CollectionNodeKind } from "../../lib/ipc/bindings";
import { CollectionSidebar } from "./CollectionSidebar";
import { collectionData, collectionError, collectionKeys, collectionNodeLabel, isCollectionDirty, type CollectionEditorTab } from "./api";
import "./collections.css";

const methods: CollectionHttpMethod[] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "CONNECT", "TRACE"];
type Props = { active: boolean; sidebarSlot: HTMLElement | null };

export function ApiCollectionsWorkspace({ active, sidebarSlot }: Props) {
  const queryClient = useQueryClient();
  const [tabs, setTabs] = useState<CollectionEditorTab[]>([]);
  const [selected, setSelected] = useState<string>("");
  const [creating, setCreating] = useState<{ id: string; parentId: string | null; kind: CollectionNodeKind } | null>(null);
  const [busy, setBusy] = useState(false);
  const [closing, setClosing] = useState<string | null>(null);
  const pendingOpen = useRef(new Set<string>());
  const tabList = useRef<HTMLDivElement>(null);
  const currentTabs = useRef(tabs);
  currentTabs.current = tabs;
  useEffect(() => {
    if (active) tabList.current?.querySelector<HTMLElement>(`[data-node-id="${selected}"]`)?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active, selected]);
  useProtectWorkspace("/api", () => currentTabs.current.some(isCollectionDirty) ? { description: "接口集合有未保存的配置", preserveOnNavigate: true, discard: () => setTabs(value => value.map(tab => ({ saved: tab.saved, draft: tab.saved }))) } : null);
  const openNode = useCallback(async (node: CollectionNode) => {
    if (currentTabs.current.some(tab => tab.saved.node.id === node.id)) { setSelected(node.id); return; }
    if (pendingOpen.current.has(node.id)) return;
    if (currentTabs.current.length + pendingOpen.current.size >= 32) { toast.warning("最多打开 32 个标签页，请先关闭部分标签。"); return; }
    pendingOpen.current.add(node.id);
    try {
      const definition = await collectionData(commands.getApiCollectionDefinition(node.id));
      setTabs(value => value.some(tab => tab.saved.node.id === node.id) ? value : [...value, { saved: definition, draft: definition }]);
      setSelected(node.id);
    } catch (error) { toast.error(collectionError(error)); }
    finally { pendingOpen.current.delete(node.id); }
  }, []);
  const closeTab = (id: string) => {
    const index = currentTabs.current.findIndex(item => item.saved.node.id === id);
    const remaining = currentTabs.current.filter(item => item.saved.node.id !== id);
    setTabs(value => value.filter(item => item.saved.node.id !== id));
    setSelected(value => value === id ? remaining[Math.min(index, remaining.length - 1)]?.saved.node.id ?? "" : value);
  };
  const tab = tabs.find(value => value.saved.node.id === selected);
  const update = (change: (value: CollectionEditorTab["draft"]) => CollectionEditorTab["draft"]) => setTabs(value => value.map(item => item.saved.node.id === selected ? { ...item, draft: change(item.draft) } : item));
  const save = async () => {
    if (!tab || busy || !isCollectionDirty(tab)) return;
    const snapshot = tab.draft;
    setBusy(true);
    try {
      const saved = await collectionData(commands.saveApiCollectionDefinition({ nodeId: snapshot.node.id, expectedRevision: tab.saved.node.revision, name: snapshot.node.name.trim(), method: snapshot.method, url: snapshot.url }));
      setTabs(value => value.map(item => item.saved.node.id !== saved.node.id ? item : { saved, draft: item.draft === snapshot ? saved : { ...item.draft, node: { ...item.draft.node, revision: saved.node.revision } } }));
      await queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      showSaveSuccessToast("接口配置已保存");
    } catch (error) { toast.error(collectionError(error)); }
    finally { setBusy(false); }
  };
  const create = async (name: string) => {
    if (!creating || busy) return;
    setBusy(true);
    try {
      const node = await collectionData(commands.createApiCollectionNode({ ...creating, name }));
      setCreating(null);
      await queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      await openNode(node);
      showSaveSuccessToast("创建成功");
    } catch (error) { toast.error(collectionError(error)); }
    finally { setBusy(false); }
  };
  const rightSlot = active ? document.getElementById("bottom-status-bar-right-slot") : null;
  return <div className="api-collections" hidden={!active} onKeyDown={event => { if (active && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") { event.preventDefault(); void save(); } }}>
    {sidebarSlot && createPortal(<CollectionSidebar active={active} selected={selected || null} onOpen={node => void openNode(node)} onCreate={(parentId, kind) => setCreating({ id: crypto.randomUUID(), parentId, kind })} />, sidebarSlot)}
    <Tabs.Root className="collection-tabs" value={selected} onValueChange={setSelected}>
      <Tabs.List ref={tabList} className="collection-tab-list" aria-label="集合工作标签页">{tabs.map(item => <div className="collection-tab" data-node-id={item.saved.node.id} data-selected={selected === item.saved.node.id} key={item.saved.node.id}>
        <Tabs.Trigger value={item.saved.node.id} aria-label={`${item.draft.node.kind === "http" ? item.draft.method : collectionNodeLabel(item.draft.node)} ${item.draft.node.name}${isCollectionDirty(item) ? "，未保存" : ""}`}><span>{item.draft.node.name}</span>{isCollectionDirty(item) && <span aria-label="未保存">•</span>}</Tabs.Trigger>
        <button type="button" className="icon-button" aria-label={`关闭 ${item.draft.node.name}`} onClick={() => isCollectionDirty(item) ? setClosing(item.saved.node.id) : closeTab(item.saved.node.id)}><X size={13} /></button>
      </div>)}</Tabs.List>
      {tab ? <Tabs.Content className="collection-tab-content" value={selected} key={selected}>
        <div className="collection-breadcrumb" aria-label="接口层级">{[...tab.draft.ancestors, tab.draft.node].map((node, index) => <span key={node.id}>{index > 0 && <span aria-hidden="true"> / </span>}{node.name}</span>)}<span className="collection-spacer" /><button type="button" className="icon-button" aria-label="保存接口配置" title="保存 (Ctrl+S)" disabled={busy || !isCollectionDirty(tab)} onClick={() => void save()}><Save size={16} /></button></div>
        <form className="collection-definition-form" onSubmit={event => { event.preventDefault(); void save(); }}>
          <label className="field-label">名称<input value={tab.draft.node.name} maxLength={128} onChange={event => update(value => ({ ...value, node: { ...value.node, name: event.target.value } }))} /></label>
          {(tab.draft.node.kind === "http" || tab.draft.node.kind === "websocket") && <div className="collection-request-address">{tab.draft.node.kind === "http" && <Select value={tab.draft.method} onValueChange={method => { if (methods.includes(method as CollectionHttpMethod)) update(value => ({ ...value, method: method as CollectionHttpMethod })); }}><SelectTrigger aria-label="请求方法"><SelectValue /></SelectTrigger><SelectContent>{methods.map(method => <SelectItem value={method} key={method}>{method}</SelectItem>)}</SelectContent></Select>}<label className="field-label collection-url-label">URL<input value={tab.draft.url} maxLength={8192} placeholder={tab.draft.node.kind === "http" ? "https://" : "wss://"} onChange={event => update(value => ({ ...value, url: event.target.value }))} /></label></div>}
          <button type="submit" className="button button--primary" disabled={busy || !isCollectionDirty(tab)}><Save size={15} />{busy ? "保存中…" : "保存"}</button>
        </form>
      </Tabs.Content> : <div className="collection-empty collection-workspace-empty"><FolderTree size={24} /><span>打开集合配置或创建接口</span></div>}
    </Tabs.Root>
    {rightSlot && createPortal(<span>{tab ? `${isCollectionDirty(tab) ? "未保存修改" : "已保存"} · ${tabs.length} 个标签` : ""}</span>, rightSlot)}
    <TextEntryDialog open={creating !== null} title={`新建${creating?.kind === "collection" ? "集合" : creating?.kind === "folder" ? "文件夹" : creating?.kind === "websocket" ? "WebSocket" : "HTTP"}`} label="名称" confirmLabel="创建" maxLength={128} pending={busy} onOpenChange={open => { if (!open) setCreating(null); }} onConfirm={name => void create(name)} />
    <ConfirmDialog open={closing !== null} title="放弃未保存修改" description="关闭后将丢弃此标签页的未保存修改。" confirmLabel="放弃并关闭" onOpenChange={open => { if (!open) setClosing(null); }} onConfirm={() => { if (closing) closeTab(closing); setClosing(null); }} />
  </div>;
}
