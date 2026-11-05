import { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { PanelImperativeHandle } from "react-resizable-panels";
import { Check, Copy, Globe, Palette, PanelLeftClose, PanelLeftOpen, Pencil, Plus, Power, Save, Search, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { ConfirmDialog, ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuSub, ContextMenuSubContent, ContextMenuSubTrigger, ContextMenuTrigger, ElementButton, ResizableHandle, ResizablePanel, ResizablePanelGroup, TextEntryDialog, showSaveSuccessToast } from "../../components/ui";
import { commands, type CollectionEnvironment, type CollectionEnvironmentAction, type CollectionKeyValue, type EnvironmentColor } from "../../lib/ipc/bindings";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { collectionData, collectionError } from "./api";
import { environmentKey, GLOBAL_ENVIRONMENT, useCollectionEnvironments } from "./environment-api";
import { CollectionKeyValueTable } from "./CollectionKeyValueTable";
import { CollectionSecretDialog, type CollectionSecretEntry } from "./CollectionSecretDialog";
import "./collections.css";
import "./environment.css";

const colors: { value: EnvironmentColor | null; label: string }[] = [{ value: null, label: "无" }, { value: "red", label: "红" }, { value: "orange", label: "橙" }, { value: "yellow", label: "黄" }, { value: "green", label: "绿" }, { value: "blue", label: "蓝" }, { value: "purple", label: "紫" }];
export function CollectionEnvironmentSettings() {
  const query = useCollectionEnvironments();
  const client = useQueryClient();
  const [selected, setSelected] = useState(GLOBAL_ENVIRONMENT);
  const [search, setSearch] = useState("");
  const [collapsed, setCollapsed] = useState(false);
  const sidebarPanel = useRef<PanelImperativeHandle>(null);
  const [draft, setDraft] = useState<{ id: string; rows: CollectionKeyValue[]; revision: number } | null>(null);
  const [entry, setEntry] = useState<CollectionSecretEntry | null>(null);
  const [secretDirty, setSecretDirty] = useState(false);
  const [pending, setPending] = useState(false);
  const inFlight = useRef(false);
  const [naming, setNaming] = useState<CollectionEnvironment | "new" | null>(null);
  const [deleting, setDeleting] = useState<CollectionEnvironment | null>(null);
  const [switchTo, setSwitchTo] = useState<string | null>(null);
  const scroll = useRef<HTMLDivElement>(null);
  const sets = query.data?.sets ?? [];
  const filtered = sets.filter(set => set.name.toLocaleLowerCase().includes(search.toLocaleLowerCase()));
  const virtual = useVirtualizer({ count: filtered.length, getScrollElement: () => scroll.current, estimateSize: () => 36, overscan: 6, getItemKey: index => filtered[index]?.id ?? index });
  const current = sets.find(set => set.id === selected);
  const rows = draft?.id === selected ? draft.rows : current?.variables ?? [];
  const dirty = !!draft && JSON.stringify(draft.rows) !== JSON.stringify(sets.find(set => set.id === draft.id)?.variables);
  const dirtyRef = useRef(dirty || secretDirty); dirtyRef.current = dirty || secretDirty;
  useProtectWorkspace("/api", () => dirtyRef.current ? { description: "环境变量集合有未保存修改", preserveOnNavigate: true, discard: async () => { await collectionData(commands.releaseApiCollectionSecrets([selected])); setDraft(null); setEntry(null); setSecretDirty(false); } } : null);
  async function mutate(action: CollectionEnvironmentAction, saved = false) {
    if (!query.data || inFlight.current) return false;
    inFlight.current = true; setPending(true);
    try {
      const next = await collectionData(commands.mutateApiCollectionEnvironment({ expectedRevision: action.type === "save" && draft ? draft.revision : query.data.revision, action }));
      client.setQueryData(environmentKey, next);
      if (action.type === "save") setDraft(null);
      if (action.type === "create" || action.type === "copy") setSelected(action.id);
      if (action.type === "delete" && action.id === selected) { setDraft(null); setSelected(GLOBAL_ENVIRONMENT); }
      setNaming(null); setDeleting(null);
      if (saved) showSaveSuccessToast("环境变量集合已保存");
      return true;
    } catch (error) { toast.error(collectionError(error)); return false; }
    finally { inFlight.current = false; setPending(false); }
  }
  function select(id: string) { if (id === selected) return; if (dirty) setSwitchTo(id); else { setSelected(id); setDraft(null); } }
  const busy = pending || !!entry;
  return <div className="api-collections collection-environments" onKeyDown={event => { if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") { event.preventDefault(); if (dirty) void mutate({ type: "save", id: selected, variables: rows }, true); } }}>
    <ResizablePanelGroup orientation="horizontal" className="environment-layout">
    <ResizablePanel id="environment-list" panelRef={sidebarPanel} defaultSize="14rem" minSize="10rem" maxSize="45%" collapsible collapsedSize="36px" onResize={size => setCollapsed(size.inPixels < 100)}>
    <aside className="environment-sidebar" data-collapsed={collapsed} aria-label="环境变量集合"><div className="collection-sidebar-tools"><button type="button" className="icon-button" aria-label={collapsed ? "展开环境变量列表" : "收起环境变量列表"} title={collapsed ? "展开环境变量列表" : "收起环境变量列表"} onClick={() => { if (sidebarPanel.current?.isCollapsed()) sidebarPanel.current.expand(); else sidebarPanel.current?.collapse(); }}>{collapsed ? <PanelLeftOpen size={16} /> : <PanelLeftClose size={16} />}</button>{!collapsed && <><label className="search-field"><Search size={16} aria-hidden="true" /><input aria-label="搜索环境变量集合" placeholder="搜索环境变量集合" value={search} onChange={event => setSearch(event.target.value)} /></label><button type="button" className="icon-button" aria-label="新建环境变量集合" title="新建环境变量集合" disabled={!query.data || busy || dirty || sets.length >= 100} onClick={() => setNaming("new")}><Plus size={16} /></button></>}</div>
      <div ref={scroll} className="environment-list" hidden={collapsed}><div style={{ height: virtual.getTotalSize(), position: "relative" }}>{virtual.getVirtualItems().map(item => { const set = filtered[item.index]; if (!set) return null; const global = set.id === GLOBAL_ENVIRONMENT; return <ContextMenu key={set.id}><ContextMenuTrigger asChild><button type="button" className="environment-list-item" aria-pressed={selected === set.id} data-selected={selected === set.id} data-color={set.color ?? "none"} style={{ position: "absolute", top: item.start, height: item.size }} disabled={busy} onClick={() => select(set.id)}><Globe size={16} /><span>{set.name}</span>{set.active && <Check size={14} aria-label="已激活" />}</button></ContextMenuTrigger><ContextMenuContent><ContextMenuItem disabled={busy || dirty} onSelect={() => void mutate({ type: "activate", id: set.id, active: !set.active })}><Power size={14} />{set.active ? "取消激活" : "激活"}</ContextMenuItem><ContextMenuItem disabled={busy || dirty || sets.length >= 100} onSelect={() => void mutate({ type: "copy", id: crypto.randomUUID(), sourceId: set.id })}><Copy size={14} />复制</ContextMenuItem><ContextMenuItem disabled={global || busy || dirty} onSelect={() => setNaming(set)}><Pencil size={14} />重命名</ContextMenuItem><ContextMenuSub><ContextMenuSubTrigger disabled={busy || dirty}><Palette size={14} />高亮</ContextMenuSubTrigger><ContextMenuSubContent>{colors.map(color => <ContextMenuItem key={color.value ?? "none"} onSelect={() => void mutate({ type: "highlight", id: set.id, color: color.value })}><span className="environment-color-dot" data-color={color.value ?? "none"} />{color.label}{set.color === color.value && <Check size={14} />}</ContextMenuItem>)}</ContextMenuSubContent></ContextMenuSub><ContextMenuSeparator /><ContextMenuItem variant="destructive" disabled={global || busy || dirty} onSelect={() => setDeleting(set)}><Trash2 size={14} />删除</ContextMenuItem></ContextMenuContent></ContextMenu>; })}</div></div>
      {query.isPending && <p className="collection-empty">正在读取…</p>}{query.error && <p role="alert" className="capture-settings__error">{collectionError(query.error)}<button className="button button--secondary" onClick={() => void query.refetch()}>重试</button></p>}{query.data && !filtered.length && <p className="collection-empty">没有匹配的集合</p>}
    </aside>
    </ResizablePanel>
    <ResizableHandle aria-label="调整环境变量列表宽度" />
    <ResizablePanel id="environment-editor" minSize="15rem"><section className="environment-detail" aria-label="环境变量编辑">{current && <><div className="environment-detail-tools"><strong>{current.name}</strong><span className="collection-spacer" />{dirty && <span>未保存</span>}<ElementButton type="primary" disabled={!dirty || busy} onClick={() => void mutate({ type: "save", id: selected, variables: rows }, true)}><Save size={16} />保存</ElementButton></div><fieldset disabled={busy}><CollectionKeyValueTable key={selected} kind="environment" disabled={busy} rows={rows} onChange={variables => setDraft(value => ({ id: selected, rows: variables, revision: value?.id === selected ? value.revision : query.data!.revision }))} onSecret={(purpose, title, onStored) => setEntry({ nodeId: selected, purpose, title, onStored })} /></fieldset></>}</section></ResizablePanel>
    </ResizablePanelGroup>
    <CollectionSecretDialog entry={entry} onClose={() => setEntry(null)} onDirty={setSecretDirty} />
    <TextEntryDialog open={naming !== null} title={naming === "new" ? "新建环境变量集合" : "重命名环境变量集合"} label="名称" initialValue={naming && naming !== "new" ? naming.name : ""} maxLength={128} pending={pending} onOpenChange={open => { if (!open) setNaming(null); }} onConfirm={name => { if (naming) void mutate(naming === "new" ? { type: "create", id: crypto.randomUUID(), name } : { type: "rename", id: naming.id, name }, true); }} />
    <ConfirmDialog open={!!deleting} title="删除环境变量集合" description={`删除“${deleting?.name ?? ""}”及其中的变量？引用此集合的接口需要重新选择环境。`} pending={pending} onOpenChange={open => { if (!open) setDeleting(null); }} onConfirm={async () => { if (deleting) await mutate({ type: "delete", id: deleting.id }); }} />
    <ConfirmDialog open={switchTo !== null} title="放弃未保存的变量修改" description="切换集合将丢弃当前未保存修改。" confirmLabel="放弃并切换" onOpenChange={open => { if (!open) setSwitchTo(null); }} onConfirm={async () => { if (switchTo) { await collectionData(commands.releaseApiCollectionSecrets([selected])); setDraft(null); setSelected(switchTo); setSwitchTo(null); } }} />
  </div>;
}
