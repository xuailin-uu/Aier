import { MoreTabs, useTabOverflow } from "../../components/ui/TabOverflow";
import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { useCollectionEnvironments } from "./environment-api";
import { CollectionEnvironmentScope, CollectionEnvironmentSelector } from "./CollectionEnvironmentSelector";
import { CollectionVariableInput } from "./CollectionVariableEditor";
import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useQueryClient } from "@tanstack/react-query";
import { Dialog, Tabs } from "radix-ui";
import { Folder, FolderOpen, FolderTree, Radio, RotateCcw, Save, Send, Square, X } from "lucide-react";
import { toast } from "sonner";
import { ConfirmDialog, PathBreadcrumb, PathBreadcrumbs, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, TextEntryDialog, showSaveSuccessToast } from "../../components/ui";
import { acquireWorkspaceLease, useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { useProtectWorkspace, useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { commands, type CaptureStatus, type CollectionViewPosition, type CollectionDeletionPreview, type CollectionHttpMethod, type CollectionNavigationAction, type CollectionNode, type CollectionNodeKind, type MutateCollectionNavigationRequest } from "../../lib/ipc/bindings";
import { CollectionSidebar } from "./CollectionSidebar";
import { CollectionConfigurationPanel } from "./CollectionConfigurationPanel";
import { CollectionSecretDialog, type CollectionSecretEntry } from "./CollectionSecretDialog";
import { collectionData, collectionDraftsFit, collectionError, collectionKeys, collectionNodeLabel, isCollectionDirty, refreshCollectionTabs, type CollectionEditorTab } from "./api";
import { useCollectionHttp } from "./useCollectionHttp";
import { CollectionUrlInput } from "./CollectionUrlInput";
import { CollectionHistoryDialog } from "./CollectionHistoryDialog";
import { CollectionHttpLayout } from "./CollectionHttpLayout";
import { CollectionHttpResponse } from "./CollectionHttpResponse";
import { CollectionWebsocketEditor,collectionWsLabels } from "./CollectionWebsocketEditor";
import { collectionHttpActive, collectionHttpLabels, collectionSize } from "./http-api";
import "./collections.css";
import "./environment.css";

const methods: CollectionHttpMethod[] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "CONNECT", "TRACE"];
function restoreCollectionSection(section: string | undefined) {
  switch (section) {
    case "message": case "parameters": case "headers": case "script":
    case "authorization": case "body": case "settings": return section;
    default: return undefined;
  }
}

type Props = { restored: CollectionViewPosition | null; onPosition: (position: CollectionViewPosition) => void; active: boolean; sidebarSlot: HTMLElement | null; capture: CaptureStatus;
  search: string; newCollectionId: string | null; onNewCollectionClose: () => void; onBusyChange: (busy: boolean) => void;
};

export function ApiCollectionsWorkspace({ restored, onPosition, active, sidebarSlot, capture, search, newCollectionId, onNewCollectionClose, onBusyChange }: Props) {
  const queryClient = useQueryClient();
  const http = useCollectionHttp(restored);
  const environments = useCollectionEnvironments();
  const httpRef = useRef(http); httpRef.current = http;
  const [pendingRequest, setPendingRequest] = useState<string | null>(null);
  const pendingRequestRef = useRef<string | null>(null);
  const [releasing, setReleasing] = useState<string | null>(null);
  const releaseInFlight = useRef(new Set<string>());
  const [tabs, setTabs] = useState<CollectionEditorTab[]>([]);
  const [selected, setSelected] = useState<string>("");
  const [newChild, setNewChild] = useState<{ id: string; parentId: string; kind: CollectionNodeKind } | null>(null);
  const creating = newCollectionId ? { id: newCollectionId, parentId: null, kind: "collection" as const } : newChild;
  const closeCreation = () => newCollectionId ? onNewCollectionClose() : setNewChild(null);
  const [busy, setBusy] = useState(false);
  const mutationInFlight = useRef(false);
  type PendingDeletion = { request: MutateCollectionNavigationRequest; node: CollectionNode };
  const [pendingDeletion, setPendingDeletion] = useState<PendingDeletion | null>(null);
  const [snapshot] = useState(restored);
  const [loadingTabs, setLoadingTabs] = useState(!!snapshot?.nodes.length);
  const navigationBusy = busy || !!releasing || !!pendingDeletion || loadingTabs;
  useEffect(() => onBusyChange(navigationBusy), [navigationBusy, onBusyChange]);
  const pendingDeletionRef = useRef(pendingDeletion); pendingDeletionRef.current = pendingDeletion;
  const [closing, setClosing] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<CollectionNode | null>(null);
  const [createDirty, setCreateDirty] = useState(false);
  const [renameDirty, setRenameDirty] = useState(false);
  useWorkspaceTabDraft("/api", !!creating && createDirty, "新建名称尚未保存。", closeCreation);
  useWorkspaceTabDraft("/api", !!renaming && renameDirty, "名称有未保存的修改。", () => setRenaming(null));
  const [deleting, setDeleting] = useState<CollectionDeletionPreview | null>(null);
  const [secretEntry, setSecretEntry] = useState<CollectionSecretEntry | null>(null);
  const [secretDirty, setSecretDirty] = useState(false);
  const [expanded, setExpanded] = useState(snapshot?.expanded ?? []);
  const [message, setMessage] = useState(snapshot?.socket ?? null);
  const { owner, observerId, observed, problem, activeCount } = http;
  const setPosition = useEffectEvent((value: CollectionViewPosition) => onPosition(value));
  useWorkspaceLease("/api", !!(loadingTabs || pendingRequest || releasing || busy), "pending");
  useWorkspaceTabLease("/api", !!(creating || renaming || deleting || secretEntry || closing || !owner || !observed || problem));
  useLayoutEffect(() => {
    if (!owner || !observerId || !observed || loadingTabs) return;
    setPosition({
      ownerId: owner, observerId, active: activeCount > 0, search, selected, expanded, socket: message,
      nodes: tabs.map(tab => tab.saved.node.id),
      revisions: Object.fromEntries(tabs.map(tab => [tab.saved.node.id, tab.saved.node.revision])),
      sections: Object.fromEntries(tabs.flatMap(tab => tab.section ? [[tab.saved.node.id, tab.section]] : [])),
    });
  }, [owner, observerId, observed, loadingTabs, activeCount, search, selected, expanded, message, tabs]);

  useEffect(() => {
    if (!snapshot?.nodes.length) return;
    let cancelled = false;
    void (async () => {
      const restoredTabs: CollectionEditorTab[] = [];
      for (const id of snapshot.nodes) {
        if (cancelled) return;
        try {
          const saved = await collectionData(commands.getApiCollectionDefinition(id));
          if (cancelled) return;
          if (saved.node.id !== id) throw new Error("接口身份已变化，请重新选择。");
          if (snapshot.revisions?.[id] !== undefined && saved.node.revision !== snapshot.revisions[id]) {
            toast.info("接口配置已在其他位置更新，已读取最新版本。");
          }
          const section = restoreCollectionSection(snapshot.sections?.[id]);
          const item = { saved, draft: saved, ...(section ? { section } : {}) };
          if (!collectionDraftsFit([...restoredTabs, item])) {
            toast.warning("当前接口已超出原有草稿预算，请关闭部分标签后重新打开。");
            continue;
          }
          restoredTabs.push(item);
        } catch (error) {
          if (!cancelled) toast.error(collectionError(error));
        }
      }
      if (cancelled) return;
      setTabs(restoredTabs);
      setSelected(restoredTabs.some(tab => tab.saved.node.id === snapshot.selected) ? snapshot.selected : restoredTabs[0]?.saved.node.id ?? "");
      setLoadingTabs(false);
    })();
    return () => { cancelled = true; };
  }, [snapshot]);
  const secretDirtyRef = useRef(false);
  secretDirtyRef.current = secretDirty;
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  const pendingOpen = useRef(new Set<string>());
  const { strip, visible, hidden } = useTabOverflow(tabs, selected, item => item.saved.node.id);
  const currentTabs = useRef(tabs);
  currentTabs.current = tabs;
  useEffect(() => () => { const ids = currentTabs.current.map(tab => tab.saved.node.id); if (ids.length) void commands.releaseApiCollectionSecrets(ids).catch(() => undefined); }, []);
  useProtectWorkspace("/api", () => secretDirtyRef.current || currentTabs.current.some(isCollectionDirty) || pendingRequestRef.current || pendingDeletionRef.current ? {
    description: "接口集合有未保存内容、活动请求或待完成的清理", preserveOnNavigate: true,
    discard: async () => {
      await httpRef.current.disconnect();
      if (pendingDeletionRef.current) {
        await collectionData(commands.mutateApiCollectionNavigation(pendingDeletionRef.current.request));
        pendingDeletionRef.current = null; setPendingDeletion(null);
      }
      await collectionData(commands.releaseApiCollectionSecrets(currentTabs.current.map(tab => tab.saved.node.id)));
      setSecretEntry(null); setSecretDirty(false); setTabs(value => value.map(tab => ({ ...tab, draft: tab.saved })));
    },
  } : null);
  const openNode = useCallback(async (node: CollectionNode) => {
    if (loadingTabs) return;
    if (currentTabs.current.some(tab => tab.saved.node.id === node.id)) { setSelected(node.id); return; }
    if (pendingOpen.current.has(node.id)) return;
    if (currentTabs.current.length + pendingOpen.current.size >= 32) { toast.warning("最多打开 32 个标签页，请先关闭部分标签。"); return; }
    pendingOpen.current.add(node.id);
    const release = acquireWorkspaceLease("/api", "pending");
    try {
      const definition = await collectionData(commands.getApiCollectionDefinition(node.id));
      if (!alive.current) return;
      if (!collectionDraftsFit([...currentTabs.current, { saved: definition, draft: definition }])) { toast.warning("标签配置已达 16 MiB 草稿预算，请先保存并关闭部分标签。"); return; }
      setTabs(value => value.some(tab => tab.saved.node.id === node.id) ? value : [...value, { saved: definition, draft: definition }]);
      setSelected(node.id);
    } catch (error) { toast.error(collectionError(error)); }
    finally { pendingOpen.current.delete(node.id); release(); }
  }, [loadingTabs]);
  const closeTab = async (id: string): Promise<boolean> => {
    if (releaseInFlight.current.has(id)) return false;
    releaseInFlight.current.add(id); setReleasing(id);
    try {
      const target = currentTabs.current.find(item => item.saved.node.id === id);
      if (target) await httpRef.current.closeNode(id);
      await collectionData(commands.releaseApiCollectionSecrets([id]));
      if (!alive.current) return false;
      const index = currentTabs.current.findIndex(item => item.saved.node.id === id);
      const remaining = currentTabs.current.filter(item => item.saved.node.id !== id);
      setTabs(value => value.filter(item => item.saved.node.id !== id));
      setSelected(value => value === id ? remaining[Math.min(index, remaining.length - 1)]?.saved.node.id ?? "" : value);
      return true;
    } catch (error) { toast.error(collectionError(error)); return false; }
    finally { releaseInFlight.current.delete(id); if (alive.current) setReleasing(null); }
  };
  const tab = tabs.find(value => value.saved.node.id === selected);
  const execution = http.executions.find(run => run.nodeId === selected);
  const socket=http.sockets.filter(value=>value.nodeId===selected).sort((a,b)=>b.startedAt.localeCompare(a.startedAt))[0];
  const running = !!execution && collectionHttpActive(execution.state);
  const follow = tab?.draft.http?.settings.followDebug ?? false;
  const protocol = tab?.draft.http?.settings.protocol;
  const followReason = protocol === "http2" || protocol === "http3" ? "跟随调试仅支持自动或 HTTP/1.1，请先调整协议" : !capture.running ? "请先在调试页面启动捕获" : capture.paused ? "调试捕获已暂停，请先恢复捕获" : "";
  const preparing = pendingRequest === selected || execution?.state === "preparing";
  const requestAction = async () => {
    if (!tab || pendingRequestRef.current || releaseInFlight.current.has(selected)) return;
    pendingRequestRef.current = selected; setPendingRequest(selected);
    try { if (running) await http.stop(selected); else await http.start(tab); }
    catch (error) { toast.error(collectionError(error)); }
    finally { pendingRequestRef.current = null; if (alive.current) setPendingRequest(null); }
  };
  const update = (change: (value: CollectionEditorTab["draft"]) => CollectionEditorTab["draft"]) => {
    const next = currentTabs.current.map(item => item.saved.node.id === selected ? { ...item, draft: change(item.draft) } : item);
    if (!collectionDraftsFit(next)) { toast.warning("配置已达 16 MiB 草稿预算，请先保存并关闭部分标签。"); return; }
    setTabs(next);
  };
  const save = async (target = tab): Promise<boolean> => {
    if (!target || mutationInFlight.current || httpRef.current.executions.some(run => run.nodeId === target.saved.node.id && run.state === "preparing") || pendingRequestRef.current === target.saved.node.id || !isCollectionDirty(target)) return false;
    const snapshot = target.draft;
    mutationInFlight.current = true; setBusy(true);
    try {
      const saved = await collectionData(commands.saveApiCollectionDefinition({ nodeId: snapshot.node.id, expectedRevision: target.saved.node.revision, name: snapshot.node.name.trim(), method: snapshot.method, url: snapshot.url, configuration: snapshot.configuration, http: snapshot.http,websocket: snapshot.websocket ?? null }));
      if (!alive.current) return false;
      setTabs(value => value.map(item => item.saved.node.id !== saved.node.id ? item : { ...item, saved, draft: item.draft === snapshot ? saved : { ...item.draft, node: { ...item.draft.node, revision: saved.node.revision } } }));
      await queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      showSaveSuccessToast("接口配置已保存");
      const paths = await collectionData(commands.getApiCollectionPaths(currentTabs.current.map(item => item.saved.node.id)));
      if (alive.current) setTabs(value => refreshCollectionTabs(value, paths));
      return true;
    } catch (error) { toast.error(collectionError(error)); return false; }
    finally { mutationInFlight.current = false; setBusy(false); }
  };
  const mutate = async (node: CollectionNode, action: CollectionNavigationAction) => {
    if (mutationInFlight.current) return;
    mutationInFlight.current = true; setBusy(true);
    const pending = pendingDeletionRef.current;
    const request = action.type === "delete" && pending?.request.nodeId === node.id ? pending.request : { mutationId: crypto.randomUUID(), nodeId: node.id, expectedRevision: node.revision, action, watchedIds: currentTabs.current.map(item => item.saved.node.id) };
    try {
      const result = await collectionData(commands.mutateApiCollectionNavigation(request));
      if (action.type === "delete" && pendingDeletionRef.current?.request.nodeId === node.id) { pendingDeletionRef.current = null; setPendingDeletion(null); }
      if (!alive.current) return;
      const remaining = currentTabs.current.filter(item => !result.deletedTabs.includes(item.saved.node.id));
      setTabs(value => value.filter(item => !result.deletedTabs.includes(item.saved.node.id)));
      setSelected(value => result.deletedTabs.includes(value) ? remaining.at(-1)?.saved.node.id ?? "" : value);
      setRenaming(null); setDeleting(null);
      try {
        const paths = await collectionData(commands.getApiCollectionPaths(remaining.map(item => item.saved.node.id)));
        if (alive.current) setTabs(value => refreshCollectionTabs(value, paths, result));
      } catch { toast.warning("目录已更新，标签路径暂未刷新，请重新打开受影响标签。"); }
      await queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      if (action.type === "copy" && result.node) await openNode(result.node);
      if (action.type === "rename" || action.type === "copy") showSaveSuccessToast(action.type === "copy" ? "接口已复制" : "名称已保存");
    } catch (error) {
      if (action.type === "delete" && error && typeof error === "object" && "code" in error) {
        if (error.code === "collection.cleanup_pending") { const next = { request, node }; pendingDeletionRef.current = next; setPendingDeletion(next); }
        else if (error.code === "collection.revision_conflict" && pendingDeletionRef.current?.request.nodeId === node.id) { pendingDeletionRef.current = null; setPendingDeletion(null); }
      }
      toast.error(collectionError(error));
    }
    finally { mutationInFlight.current = false; if (alive.current) setBusy(false); }
  };
  const action = async (node: CollectionNode, value: "rename" | "delete" | "copy" | "copyUrl") => {
    if (value === "rename") { setRenaming(node); return; }
    if (value === "copy") { await mutate(node, { type: "copy", id: crypto.randomUUID() }); return; }
    if (value === "delete") {
      const pending = pendingDeletionRef.current?.request;
      if (pending?.nodeId === node.id && pending.action.type === "delete") { setDeleting({ node, count: pending.action.expectedCount }); return; }
      if (mutationInFlight.current) return;
      mutationInFlight.current = true; setBusy(true);
      try { const preview = await collectionData(commands.previewApiCollectionDeletion(node.id)); if (alive.current) setDeleting(preview); }
      catch (error) { toast.error(collectionError(error)); }
      finally { mutationInFlight.current = false; if (alive.current) setBusy(false); }
      return;
    }
    try {
      const definition = await collectionData(commands.getApiCollectionDefinition(node.id));
      if (!definition.url) { toast.warning("接口尚未填写 URL"); return; }
      await navigator.clipboard.writeText(definition.url);
      toast.success("URL 已复制");
    } catch (error) { toast.error(collectionError(error)); }
  };
  const create = async (name: string) => {
    if (!creating || mutationInFlight.current) return;
    mutationInFlight.current = true; setBusy(true);
    try {
      const node = await collectionData(commands.createApiCollectionNode({ ...creating, name }));
      closeCreation();
      await queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      await openNode(node);
      showSaveSuccessToast("创建成功");
    } catch (error) { toast.error(collectionError(error)); }
    finally { mutationInFlight.current = false; setBusy(false); }
  };
  const configurationPanel = tab && <CollectionConfigurationPanel definition={tab.draft} revision={tab.saved.node.revision} owner={http.owner} onHttpChange={http => update(value => ({ ...value, http }))} canChange={draft => collectionDraftsFit(currentTabs.current.map(item => item.saved.node.id === selected ? { ...item, draft } : item))} section={tab.section ?? "parameters"} onSection={section => setTabs(value => value.map(item => item.saved.node.id === selected ? { ...item, section } : item))} onChange={configuration => update(value => ({ ...value, configuration }))} onSave={() => void save()} onSecret={(purpose, title, onStored, row) => setSecretEntry({ nodeId: selected, purpose, title, onStored, row, authorization: tab.draft.configuration.authorization })} />;
  const statusTargets = useStatusBarTargets("/api", active);
  const leftSlot = statusTargets?.left;
  const rightSlot = statusTargets?.right;
  return <CollectionEnvironmentScope catalog={environments.data} selected={tab?.draft.configuration.environmentId ?? null}><div className="api-collections" hidden={!active} onKeyDown={event => { if (active && !event.defaultPrevented && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") { event.preventDefault(); void save(); } }}>
    {sidebarSlot && createPortal(<CollectionSidebar initialExpanded={expanded} onExpanded={setExpanded} active={active} search={search} busy={navigationBusy} selected={selected || null} onOpen={node => void openNode(node)} onCreate={(parentId, kind) => setNewChild({ id: crypto.randomUUID(), parentId, kind })} onAction={(node, value) => void action(node, value)} onMove={(node, target, placement) => void mutate(node, { type: "move", targetId: target.id, placement })} />, sidebarSlot)}
    <Tabs.Root className="collection-tabs" value={selected} onValueChange={setSelected}>
      <div ref={strip} className="terminal-tabs collection-tab-list tab-strip" hidden={!tabs.length}>
      <Tabs.List className="terminal-tabs__list" aria-label="集合工作标签页">{visible.map(item => <div className={selected === item.saved.node.id ? "terminal-tab is-active" : "terminal-tab"} data-node-id={item.saved.node.id} key={item.saved.node.id}>
        <Tabs.Trigger className="terminal-tab__select" value={item.saved.node.id} aria-label={`${item.draft.node.kind === "http" ? item.draft.method : collectionNodeLabel(item.draft.node)} ${item.draft.node.name}${isCollectionDirty(item) ? "，未保存" : ""}`}>{item.draft.node.kind === "http" ? <span className="collection-method" data-method={item.draft.method}>{item.draft.method}</span> : item.draft.node.kind === "websocket" ? <span className="collection-method" data-method="WS">WS</span> : item.saved.node.id === selected ? <FolderOpen className="collection-folder" size={14} /> : <Folder className="collection-folder" size={14} />}<span title={item.draft.node.name}>{item.draft.node.name}</span>{isCollectionDirty(item) && <span aria-label="未保存">•</span>}</Tabs.Trigger>
        <button type="button" className="terminal-tab__close" aria-label={`关闭 ${item.draft.node.name}`} disabled={releaseInFlight.current.has(item.saved.node.id)} onClick={() => isCollectionDirty(item) ? setClosing(item.saved.node.id) : void closeTab(item.saved.node.id)}><X size={13} /></button>
      </div>)}</Tabs.List>
      <MoreTabs tabs={hidden} getKey={item => item.saved.node.id} label="更多集合工作标签"
        render={item => <span>{item.draft.node.kind === "http" ? item.draft.method + " " : item.draft.node.kind === "websocket" ? "WS " : ""}{item.draft.node.name}{isCollectionDirty(item) && " •"}</span>}
        onSelect={item => setSelected(item.saved.node.id)} />
      </div>
      {tab ? <Tabs.Content className="collection-tab-content" data-kind={tab.draft.node.kind} value={selected} key={selected}>
        <div className="collection-breadcrumb">
          <PathBreadcrumbs aria-label="接口层级">
            {tab.draft.ancestors.map((node, index) => <PathBreadcrumb key={node.id} separator={index > 0}>
              <button type="button" onClick={() => void openNode(node)}>{node.name}</button>
            </PathBreadcrumb>)}
            <PathBreadcrumb separator={tab.draft.ancestors.length > 0}><span aria-current="page">{tab.draft.node.name}</span></PathBreadcrumb>
          </PathBreadcrumbs>
          <CollectionEnvironmentSelector catalog={environments.data} selected={tab.draft.configuration.environmentId ?? null} disabled={busy || !!releasing || running || preparing || !!socket && ["connecting", "connected", "closing"].includes(socket.state)} onChange={environmentId => update(value => ({ ...value, configuration: { ...value.configuration, environmentId } }))} /><CollectionHistoryDialog key={tab.draft.node.collectionId} collectionId={tab.draft.node.collectionId} /><button type="button" className="icon-button" aria-label="保存接口配置" title="保存 (Ctrl+S)" disabled={busy || !!releasing || preparing || !isCollectionDirty(tab)} onClick={() => void save()}><Save size={16} /></button></div>
        {tab.draft.node.kind === "http" ? <CollectionHttpLayout
          onSubmit={event => { event.preventDefault(); void requestAction(); }}
          address={<>
            <Select value={tab.draft.method} onValueChange={method => { if (methods.includes(method as CollectionHttpMethod)) update(value => ({ ...value, method: method as CollectionHttpMethod })); }}><SelectTrigger aria-label="请求方法"><SelectValue /></SelectTrigger><SelectContent>{methods.map(method => <SelectItem value={method} key={method}><span className="collection-method" data-method={method}>{method}</span></SelectItem>)}</SelectContent></Select>
            <CollectionUrlInput key={selected} collectionId={tab.draft.node.collectionId} value={tab.draft.url} enabled={tab.draft.http?.settings.urlSuggestions ?? false} onChange={url => update(value => ({ ...value, url }))} />
            <button type="button" className="icon-button collection-follow" aria-label="跟随调试" aria-pressed={follow} title={followReason || (follow ? "已开启跟随调试，自动使用 HTTP/1.1" : "开启跟随调试")} disabled={!follow && !!followReason || preparing} onClick={() => update(value => value.http ? { ...value, http: { ...value.http, settings: { ...value.http.settings, followDebug: !follow } } } : value)}><Radio size={16} /></button>
            {http.problem ? <button type="button" className="button button--primary" onClick={http.reconnect}>重新连接</button> : <button type="submit" className="button button--primary" disabled={busy || !!releasing || !!pendingRequest || !http.owner || execution?.state === "cancelling" || !running && follow && !!followReason} title={!running && follow ? followReason : undefined} aria-label={running ? "取消请求" : "发送请求"}>{running ? <Square size={15} /> : <Send size={15} />}{running ? "取消" : "发送"}</button>}
          </>}
          request={configurationPanel}
          response={active && http.owner && <CollectionHttpResponse key={selected} owner={http.owner} execution={execution} />}
        /> : tab.draft.node.kind==="websocket" ? <CollectionWebsocketEditor visible={active} initial={message} onPosition={setMessage} definition={tab.draft} owner={http.owner} session={socket} section={tab.section??"message"} onSection={section=>setTabs(value=>value.map(item=>item.saved.node.id===selected?{...item,section}:item))} onChange={draft=>update(()=>draft)} canChange={draft=>collectionDraftsFit(currentTabs.current.map(item=>item.saved.node.id===selected?{...item,draft}:item))} onSave={()=>void save()} onConnect={()=>http.startSocket(tab)} onDisconnect={()=>socket?http.stopSocket(socket.sessionId):Promise.resolve()} followReason={followReason} problem={http.problem} onReconnect={http.reconnect} releasing={!!releasing||busy} onSecret={(purpose,title,onStored,row)=>setSecretEntry({nodeId:selected,purpose,title,onStored,row})} /> : <>
          <form className="collection-definition-form" onSubmit={event => { event.preventDefault(); void save(); }}>
            <label className="field-label">名称<CollectionVariableInput aria-label="名称" value={tab.draft.node.name} maxLength={128} onValueChange={name => update(value => ({ ...value, node: { ...value.node, name } }))} /></label>
          </form>
          {configurationPanel}
        </>}
      </Tabs.Content> : <div className="empty-panel capture-empty"><FolderTree size={24} aria-hidden="true" /><strong>尚未打开接口</strong><p>在左侧集合的“新建”菜单中创建 HTTP 或 WebSocket 接口</p></div>}
    </Tabs.Root>
    {leftSlot && (http.activeCount > 0 || pendingDeletion) && createPortal(<span>{http.activeCount > 0 ? `正在执行 ${http.activeCount} 个请求` : ""}{pendingDeletion ? `${http.activeCount > 0 ? " · " : ""}删除操作待完成` : ""}</span>, leftSlot)}
    {rightSlot && createPortal(<><span>{socket ? `${collectionWsLabels[socket.state]} · 发送 ${socket.sentMessages} · 接收 ${socket.receivedMessages}` : execution ? `${collectionHttpLabels[execution.state]} · ${execution.durationMs} ms · ${collectionSize(execution.receivedBytes)}` : tab ? `${isCollectionDirty(tab) ? "未保存修改" : "已保存"} · ${tabs.length} 个标签` : ""}</span>{pendingDeletion && <button type="button" className="bottom-status-bar__toggle collection-cleanup-retry" title="重试删除与资源清理" aria-label="重试集合清理" disabled={busy || !!releasing} onClick={() => void mutate(pendingDeletion.node, pendingDeletion.request.action)}><RotateCcw size={14} /></button>}</>, rightSlot)}
    <CollectionSecretDialog entry={secretEntry} onClose={() => setSecretEntry(null)} onDirty={setSecretDirty} />
    <TextEntryDialog open={creating !== null} onDirtyChange={setCreateDirty} title={`新建${creating?.kind === "collection" ? "集合" : creating?.kind === "folder" ? "文件夹" : creating?.kind === "websocket" ? "WebSocket" : "HTTP"}`} label="名称" confirmLabel="创建" maxLength={128} pending={busy} onOpenChange={open => { if (!open) closeCreation(); }} onConfirm={name => void create(name)} />
    <TextEntryDialog open={renaming !== null} onDirtyChange={setRenameDirty} title="重命名" label="名称" initialValue={renaming?.name ?? ""} confirmLabel="保存" maxLength={128} pending={busy} onOpenChange={open => { if (!open) setRenaming(null); }} onConfirm={name => { if (renaming) void mutate(renaming, { type: "rename", name }); }} />
    <ConfirmDialog open={deleting !== null} title="删除目录与接口" description={deleting ? `将删除“${deleting.node.name}”及其后代，共 ${deleting.count} 个节点。${tabs.some(item => (item.saved.node.id === deleting.node.id || item.saved.ancestors.some(ancestor => ancestor.id === deleting.node.id)) && isCollectionDirty(item)) ? "受影响标签的未保存修改也将丢弃。" : ""}此操作无法撤销。` : ""} pending={busy} onOpenChange={open => { if (!open) setDeleting(null); }} onConfirm={async () => { if (deleting) await mutate(deleting.node, { type: "delete", expectedCount: deleting.count }); }} />
    <Dialog.Root open={closing !== null} onOpenChange={open => { if (!open && !busy && !releasing) setClosing(null); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content dialog-content--small collection-close-dialog"><Dialog.Title>关闭未保存标签</Dialog.Title><Dialog.Description>保存修改后关闭，或放弃此标签页的修改。</Dialog.Description><div className="dialog-actions"><button type="button" className="button button--secondary" disabled={busy || !!releasing} onClick={() => setClosing(null)}>取消</button><button type="button" className="button button--destructive" disabled={busy || !!releasing} onClick={() => void (async () => { if (closing && await closeTab(closing)) setClosing(null); })()}>放弃并关闭</button><button type="button" className="button button--primary" disabled={busy || !!releasing} onClick={() => void (async () => { const target = currentTabs.current.find(item => item.saved.node.id === closing); if (target && await save(target)) { if (await closeTab(target.saved.node.id)) setClosing(null); } })()}>保存并关闭</button></div></Dialog.Content></Dialog.Portal></Dialog.Root>
  </div></CollectionEnvironmentScope>;
}
