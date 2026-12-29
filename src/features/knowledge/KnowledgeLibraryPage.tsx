import { SearchField } from "../../components/ui/SearchField";
import { PageControls } from "../../components/ui/PageControls";
import { useWorkspaceLease, useWorkspaceTabLease, usePageValue, useWorkspaceVisible } from "../../lib/workspace-resources";
import ConfigProvider from "antd/es/config-provider";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { useDeferredValue, useEffect, useMemo, useState } from "react";
import { useLocation } from "react-router-dom";
import { notificationKnowledgeBaseParam } from "../../lib/task-completion-navigation";
import { useMutation, useMutationState, useQuery, useQueryClient } from "@tanstack/react-query";
import {  BookOpen, ChevronLeft, Copy, Database, FileScan, Info, Layers, MoreHorizontal, Pin, PinOff, Plus, SlidersHorizontal, Star, Trash2 } from "lucide-react";
import { Dialog } from "radix-ui";
import { toast } from "sonner";

import "element-theme-default/lib/button.css";
import "element-theme-default/lib/card.css";
import { ConfirmDialog, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger, ElementButton as Button, ElementCard as Card, ToggleGroup, ToggleGroupItem, showSaveSuccessToast } from "../../components/ui";
import { commands, type KnowledgeBase, type SaveKnowledgeBaseRequest } from "../../lib/ipc/bindings";
import { KnowledgeBaseForm } from "./KnowledgeBaseForm";
import { KnowledgeCardSkeletons, knowledgeSkeletonTheme } from "./KnowledgeCardSkeletons";
import { KnowledgeCover } from "./KnowledgeCover";
import { KnowledgeDocumentsPage } from "./KnowledgeDocumentsPage";
import { KnowledgeConfiguration } from "./KnowledgeConfiguration";
import { knowledgeSections, type KnowledgeSection } from "./knowledge-settings";
import { commandData, knowledgeErrorMessage } from "./ipc";
import { applyKnowledgeFavorite, filterKnowledgeBases, knowledgePageSize } from "./knowledge-model";
import { useKnowledgePreferences } from "../../stores/knowledge-preferences";
import "./knowledge.css";

const knowledgeQueryKey = ["knowledge", "bases"] as const;
const emptyBases: KnowledgeBase[] = [];
const favoriteMutationKey = ["knowledge", "favorite"] as const;

type Mutation =
  | { kind: "create"; value: SaveKnowledgeBaseRequest }
  | { kind: "update"; value: SaveKnowledgeBaseRequest }
  | { kind: "duplicate"; id: string; copyId: string }
  | { kind: "delete"; id: string };

export function KnowledgeLibraryPage() {
  const client = useQueryClient();
  const reduceMotion = useReducedMotion();
  const fadeTransition = { duration: reduceMotion ? 0 : 0.18 };
  const active = useWorkspaceVisible();
  const [search, setSearch] = usePageValue("/ai/knowledge", "search", "");
  const deferredSearch = useDeferredValue(search);
  const [filter, setFilter] = usePageValue("/ai/knowledge", "filter", "all");
  const [page, setPage] = usePageValue("/ai/knowledge", "page", 0);
  const [selectedId, setSelectedId] = usePageValue<string | null>("/ai/knowledge", "baseId", null);
  const [creating, setCreating] = useState(false);
  const [managementPage, setManagementPage] = usePageValue<"documents" | "configuration">("/ai/knowledge", "managementPage", "documents");
  const pinnedIds = useKnowledgePreferences((state) => state.pinnedIds);
  const setPinnedIds = useKnowledgePreferences((state) => state.setPinnedIds);
  const [deleteTarget, setDeleteTarget] = useState<KnowledgeBase | null>(null);
  const [dirty, setDirty] = useState(false);
  const [confirmBack, setConfirmBack] = useState(false);
  const [section, setSection] = usePageValue<KnowledgeSection>("/ai/knowledge", "section", "general");
  const [nextSection, setNextSection] = useState<KnowledgeSection | null>(null);
  const [configPending, setConfigPending] = useState(false);
  const query = useQuery({
    queryKey: knowledgeQueryKey,
    enabled: active && !dirty && !configPending && !creating,
    gcTime: 60_000,
    queryFn: () => commandData(commands.listKnowledgeBases()),
  });
  const bases = query.data ?? emptyBases;
  const selected = bases.find((base) => base.id === selectedId);
  const sectionMeta = knowledgeSections.find((entry) => entry.id === section)!;
  const filtered = useMemo(() => filterKnowledgeBases(bases, deferredSearch, filter === "favorites").sort((a, b) => Number(pinnedIds.includes(b.id)) - Number(pinnedIds.includes(a.id))), [bases, deferredSearch, filter, pinnedIds]);
  const pages = Math.max(1, Math.ceil(filtered.length / knowledgePageSize));
  const safePage = Math.min(page, pages - 1);
  const visible = filtered.slice(safePage * knowledgePageSize, (safePage + 1) * knowledgePageSize);

  const mutation = useMutation({
    mutationFn: async (action: Mutation): Promise<KnowledgeBase | null> => {
      switch (action.kind) {
        case "create": return commandData(commands.createKnowledgeBase(action.value));
        case "update": return commandData(commands.updateKnowledgeBase(action.value));
        case "duplicate": return commandData(commands.duplicateKnowledgeBase({ knowledgeBaseId: action.id, copyId: action.copyId }));
        case "delete": await commandData(commands.deleteKnowledgeBase({ knowledgeBaseId: action.id })); return null;
      }
    },
    onSuccess: (result, action) => {
      client.setQueryData<KnowledgeBase[]>(knowledgeQueryKey, (previous = []) => {
        const id = action.kind === "create" || action.kind === "update" ? action.value.knowledgeBaseId : action.kind === "duplicate" ? action.copyId : action.id;
        const next = previous.filter((base) => base.id !== id);
        if (result) next.push(result);
        return next.sort((a, b) => b.updatedAt.localeCompare(a.updatedAt) || a.id.localeCompare(b.id));
      });
      if (action.kind === "create") { setCreating(false); setManagementPage("configuration"); setSection("general"); setSelectedId(result!.id); setDirty(false); }
      if (action.kind === "update") setDirty(false);
      if (action.kind === "duplicate") { setPage(0); setSearch(""); setFilter("all"); }
      if (action.kind === "delete") {
        setPinnedIds(pinnedIds.filter((id) => id !== action.id));
        setDeleteTarget(null);
        if (selectedId === action.id) { setSelectedId(null); setDirty(false); }
        client.removeQueries({ queryKey: ["knowledge", "cover", action.id] });
        void client.invalidateQueries({ queryKey: ["knowledge", "documents", action.id, "evidence"] });
      }
      if (action.kind === "create" || action.kind === "update" || action.kind === "duplicate") {
        showSaveSuccessToast(action.kind === "create" ? "知识库已创建" : action.kind === "duplicate" ? "副本已创建" : "知识库已保存");
      }
    },
    onError: (error) => toast.error("知识库操作失败", { description: knowledgeErrorMessage(error) }),
  });
  // Favoriting updates only the affected field, retaining card order and cover cache keys.
  const favoriteMutation = useMutation({
    mutationKey: favoriteMutationKey,
    gcTime: 0,
    mutationFn: ({ id, favorite }: { id: string; favorite: boolean }) => commandData(commands.setKnowledgeBaseFavorite({ knowledgeBaseId: id, favorite })),
    onSuccess: (result) => client.setQueryData<KnowledgeBase[]>(knowledgeQueryKey, (previous = []) => applyKnowledgeFavorite(previous, result.id, result.favorite)),
    onError: (error) => toast.error("收藏操作失败", { description: knowledgeErrorMessage(error) }),
  });
  const favoritePendingIds = useMutationState({
    filters: { mutationKey: favoriteMutationKey, status: "pending" },
    select: (entry) => {
      const variables: unknown = entry.state.variables;
      return variables && typeof variables === "object" && "id" in variables && typeof variables.id === "string" ? variables.id : null;
    },
  });
  const pending = mutation.isPending || configPending;
  useWorkspaceTabLease("/ai/knowledge", dirty || creating || !!deleteTarget);
  useWorkspaceLease("/ai/knowledge", pending || favoritePendingIds.length > 0, "pending");

  const location = useLocation();
  const [handledNotification, setHandledNotification] = usePageValue<string | null>("/ai/knowledge", "baseNotification", null);
  useEffect(() => {
    if (!active || !query.isSuccess || query.isFetching || dirty || pending || creating) return;
    if (selectedId && !selected) {
      setSelectedId(null);
      toast.info("该知识库已删除或无法读取。");
    }
    if (location.pathname !== "/ai/knowledge") return;
    const id = new URLSearchParams(location.search).get(notificationKnowledgeBaseParam);
    if (!id || handledNotification === location.key) return;
    setHandledNotification(location.key);
    if (!bases.some(base => base.id === id)) {
      toast.info("该知识库已删除或无法读取。");
      return;
    }
    setManagementPage("documents");
    setSection("general");
    setSelectedId(id);
  }, [active, bases, creating, dirty, location.key, location.pathname, location.search, pending, query.isSuccess,
    query.isFetching, handledNotification, selectedId, selected, setSelectedId, setSection, setManagementPage, setHandledNotification]);

  function open(base: KnowledgeBase, target: KnowledgeSection | "documents" = "documents") { setDirty(false); setManagementPage(target === "documents" ? "documents" : "configuration"); setSection(target === "documents" ? "general" : target); setSelectedId(base.id); }
  function navigateSection(value: KnowledgeSection) {
    if (value === section || pending) return;
    if (dirty) { setNextSection(value); setConfirmBack(true); } else { setDirty(false); setSection(value); }
  }
  function back() { setNextSection(null); if (dirty) setConfirmBack(true); else setSelectedId(null); }
  // Event handlers consume rejections; mutation state and Toast own the feedback.
  async function run(action: Mutation) { try { await mutation.mutateAsync(action); } catch { /* shown by onError */ } }

  return (
    <section className="knowledge-page" aria-label="知识库">
      {selected && managementPage === "documents" ? <KnowledgeDocumentsPage key={selected.id} base={selected} onBack={() => setSelectedId(null)} onConfigure={() => { setSection("general"); setManagementPage("configuration"); }} /> : selected ? (
        <div className="knowledge-detail">
          <aside className="knowledge-navigation" aria-label="知识库配置">
            <button type="button" className="icon-button knowledge-back" title="返回知识库" aria-label="返回知识库" disabled={pending} onClick={back}><ChevronLeft size={18} aria-hidden="true" /></button>
            <strong className="knowledge-navigation-title" title={selected.name}>{selected.name}</strong>
            <div className="knowledge-navigation-group">
              <span>基础</span>
              {knowledgeSections.slice(0, 3).map((entry, index) => {
                const Icon = [Info, SlidersHorizontal, Database][index]!;
                return <Button key={entry.id} className={`settings-action knowledge-navigation-item${section === entry.id ? " is-active" : ""}`} disabled={pending} aria-label={`${entry.label}${section === entry.id ? "，当前页面" : ""}`} onClick={() => navigateSection(entry.id)}><Icon size={15} aria-hidden="true" />{entry.label}</Button>;
              })}
            </div>
            <div className="knowledge-navigation-group">
              <span>索引与解析</span>
              {knowledgeSections.slice(3).map((entry, index) => {
                const Icon = [FileScan, Layers][index]!;
                return <Button key={entry.id} className={`settings-action knowledge-navigation-item${section === entry.id ? " is-active" : ""}`} disabled={pending} aria-label={`${entry.label}${section === entry.id ? "，当前页面" : ""}`} onClick={() => navigateSection(entry.id)}><Icon size={15} aria-hidden="true" />{entry.label}</Button>;
              })}
            </div>
          </aside>
          <div className="knowledge-detail-content">
            <header className="knowledge-detail-header"><div><h2>{sectionMeta.label}</h2><p>{sectionMeta.description}</p></div>
              {section === "general" && <Button className="settings-action settings-action--delete" disabled={pending} onClick={() => setDeleteTarget(selected)}><Trash2 size={15} aria-hidden="true" />删除知识库</Button>}
            </header>
            {section === "general" ? <KnowledgeBaseForm key={`${selected.id}:${selected.updatedAt}`} base={selected} pending={pending} onDirtyChange={setDirty} onSave={async (value) => { await mutation.mutateAsync({ kind: "update", value }); }} /> : <KnowledgeConfiguration key={`${selected.id}:${section}`} id={selected.id} section={section} onDirtyChange={setDirty} onPendingChange={setConfigPending} />}

          </div>
        </div>
      ) : active ? (
        <div className="knowledge-library">
          <aside className="knowledge-filters" aria-label="知识库筛选">
            <ToggleGroup type="single" orientation="vertical" value={filter} onValueChange={(value) => { if (value) { setFilter(value); setPage(0); } }} aria-label="知识库筛选">
              <ToggleGroupItem value="all"><BookOpen size={16} aria-hidden="true" />全部</ToggleGroupItem>
              <ToggleGroupItem value="favorites"><Star size={16} aria-hidden="true" />收藏</ToggleGroupItem>
            </ToggleGroup>
          </aside>
          <div className="knowledge-library-content">
          <header className="knowledge-toolbar">
            <SearchField
              className="knowledge-search"
              aria-label="搜索知识库"
              placeholder="搜索知识库名称或描述" maxLength={200}
              value={search}
              onValueChange={value => { setSearch(value); setPage(0); }}
            />
            <Button className="settings-action settings-action--primary" disabled={pending || query.isPending || query.isError || bases.length >= 256} onClick={() => setCreating(true)}><Plus size={15} aria-hidden="true" />新建知识库</Button>
          </header>
          <div className="knowledge-list" aria-busy={query.isPending}><ConfigProvider theme={knowledgeSkeletonTheme}><AnimatePresence mode="wait">
            {query.isPending ? <motion.div key="loading" initial={false} exit={{ opacity: 0 }} transition={{ duration: 0 }}><KnowledgeCardSkeletons /></motion.div> : query.isError ? (
              <motion.div key="error" className="empty-panel knowledge-empty" role="alert" initial={false} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={fadeTransition}><p>{knowledgeErrorMessage(query.error)}</p><Button className="settings-action" onClick={() => void query.refetch()}>重试</Button></motion.div>
            ) : visible.length === 0 ? (
              <motion.div key="empty" className="empty-panel knowledge-empty" initial={false} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={fadeTransition}><BookOpen size={32} aria-hidden="true" /><h2>{search || filter === "favorites" ? "没有符合条件的知识库" : "还没有知识库"}</h2><p>{search || filter === "favorites" ? "调整搜索条件，或切换到全部知识库。" : "新建知识库，设置名称、描述与封面。"}</p></motion.div>
            ) : (
              <motion.div key={`cards:${safePage}`} className="knowledge-grid" initial={false} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={fadeTransition}>
                {visible.map((base) => (
                  <Card className="knowledge-card" key={base.id} bodyStyle={{ padding: 0 }}>
                    <button className="knowledge-card-open" type="button" disabled={pending} aria-label={`打开知识库：${base.name}`} onClick={() => open(base)}>
                      <KnowledgeCover base={base} background><span className="knowledge-card-copy"><h3 title={base.name}>{base.name}</h3><p>{base.description || "暂无简介"}</p></span></KnowledgeCover>
                    </button>
                    <div className="knowledge-card-actions">
                      {pinnedIds.includes(base.id) && <button type="button" className="icon-button knowledge-pin" title="取消置顶" aria-label={`取消置顶：${base.name}`} disabled={pending} onClick={() => setPinnedIds(pinnedIds.filter((id) => id !== base.id))}><Pin size={14} aria-hidden="true" /></button>}
                      <button type="button" className="icon-button" disabled={pending || favoritePendingIds.includes(base.id)} aria-busy={favoritePendingIds.includes(base.id)} aria-label={base.favorite ? `取消收藏：${base.name}` : `收藏：${base.name}`} aria-pressed={base.favorite} onClick={() => favoriteMutation.mutate({ id: base.id, favorite: !base.favorite })}><Star size={16} fill={base.favorite ? "currentColor" : "none"} aria-hidden="true" /></button>
                      <DropdownMenu><DropdownMenuTrigger asChild><button type="button" className="icon-button" disabled={pending} aria-label={`更多操作：${base.name}`}><MoreHorizontal size={17} aria-hidden="true" /></button></DropdownMenuTrigger>
                        <DropdownMenuContent align="end">
                          <DropdownMenuItem disabled={pending} onSelect={() => setPinnedIds(pinnedIds.includes(base.id) ? pinnedIds.filter((id) => id !== base.id) : [...pinnedIds.filter((id) => bases.some((item) => item.id === id)), base.id])}>{pinnedIds.includes(base.id) ? <PinOff size={15} aria-hidden="true" /> : <Pin size={15} aria-hidden="true" />}{pinnedIds.includes(base.id) ? "取消置顶" : "置顶"}</DropdownMenuItem>
                          <DropdownMenuItem disabled={pending || bases.length >= 256} onSelect={() => void run({ kind: "duplicate", id: base.id, copyId: crypto.randomUUID() })}><Copy size={15} aria-hidden="true" />创建副本</DropdownMenuItem>
                          <DropdownMenuItem onSelect={() => open(base, "general")}><SlidersHorizontal size={15} aria-hidden="true" />编辑</DropdownMenuItem>
                          <DropdownMenuSeparator />
                          <DropdownMenuItem variant="destructive" onSelect={() => setDeleteTarget(base)}><Trash2 size={15} aria-hidden="true" />删除</DropdownMenuItem>
                        </DropdownMenuContent>
                      </DropdownMenu>
                    </div>
                  </Card>
                ))}
              </motion.div>
            )}
          </AnimatePresence></ConfigProvider></div>
          {!query.isPending && !query.isError && <nav className="knowledge-pagination" aria-label="知识库分页"><span>{filtered.length} 个知识库 · {safePage + 1} / {pages}</span>
            <PageControls
              previous={{ disabled: safePage === 0, onClick: () => setPage(safePage - 1) }}
              next={{ disabled: safePage + 1 >= pages, onClick: () => setPage(safePage + 1) }}
            />
          </nav>}
          </div>
        </div>
      ) : null}
      <Dialog.Root open={creating} onOpenChange={(value) => { if (!pending) setCreating(value); }}>
        <Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content workspace-dialog knowledge-dialog" onInteractOutside={(event) => event.preventDefault()} onEscapeKeyDown={(event) => { if (pending) event.preventDefault(); }}>
          <Dialog.Title>新建知识库</Dialog.Title><Dialog.Description>填写基本信息，创建后可进入知识库管理。</Dialog.Description>
          {creating && <KnowledgeBaseForm dialog pending={pending} onCancel={() => setCreating(false)} onSave={async (value) => { await mutation.mutateAsync({ kind: "create", value }); }} />}
        </Dialog.Content></Dialog.Portal>
      </Dialog.Root>
      <ConfirmDialog open={deleteTarget !== null} title="删除知识库？" description={`将删除“${deleteTarget?.name ?? ""}”及其封面，此操作无法撤销。`} pending={pending} contentClassName="workspace-dialog" onOpenChange={(value) => { if (!value) setDeleteTarget(null); }} onConfirm={async () => { if (deleteTarget && !pending) await run({ kind: "delete", id: deleteTarget.id }); }} />
      <ConfirmDialog open={confirmBack} title="放弃未保存的更改？" description="离开当前页面会丢弃本次未保存的修改。" confirmLabel="放弃更改" onOpenChange={setConfirmBack} onConfirm={() => { setDirty(false); if (nextSection) setSection(nextSection); else setSelectedId(null); setNextSection(null); setConfirmBack(false); }} />
    </section>
  );
}
