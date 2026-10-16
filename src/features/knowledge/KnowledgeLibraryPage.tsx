import { useDeferredValue, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, BookOpen, ChevronLeft, ChevronRight, Database, Eye, FileScan, Info, Layers, MoreHorizontal, Pencil, Plus, Search, SlidersHorizontal, Star, Trash2 } from "lucide-react";
import { Dialog } from "radix-ui";
import { toast } from "sonner";

import "element-theme-default/lib/button.css";
import "element-theme-default/lib/card.css";
import { ConfirmDialog, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger, ElementButton as Button, ElementCard as Card, ToggleGroup, ToggleGroupItem, showSaveSuccessToast } from "../../components/ui";
import { commands, type KnowledgeBase, type SaveKnowledgeBaseRequest } from "../../lib/ipc/bindings";
import { KnowledgeBaseForm } from "./KnowledgeBaseForm";
import { KnowledgeCover } from "./KnowledgeCover";
import { KnowledgeConfiguration } from "./KnowledgeConfiguration";
import { knowledgeSections, type KnowledgeSection } from "./knowledge-settings";
import { commandData, knowledgeErrorMessage } from "./ipc";
import { filterKnowledgeBases, knowledgePageSize } from "./knowledge-model";
import "./knowledge.css";

const knowledgeQueryKey = ["knowledge", "bases"] as const;
const emptyBases: KnowledgeBase[] = [];

type Mutation =
  | { kind: "create"; value: SaveKnowledgeBaseRequest }
  | { kind: "update"; value: SaveKnowledgeBaseRequest }
  | { kind: "rename"; id: string; name: string }
  | { kind: "favorite"; id: string; favorite: boolean }
  | { kind: "delete"; id: string };

export function KnowledgeLibraryPage() {
  const client = useQueryClient();
  const query = useQuery({ queryKey: knowledgeQueryKey, queryFn: () => commandData(commands.listKnowledgeBases()) });
  const bases = query.data ?? emptyBases;
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);
  const [filter, setFilter] = useState("all");
  const [page, setPage] = useState(0);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const selected = bases.find((base) => base.id === selectedId);
  const [creating, setCreating] = useState(false);
  const [renameTarget, setRenameTarget] = useState<KnowledgeBase | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [deleteTarget, setDeleteTarget] = useState<KnowledgeBase | null>(null);
  const [dirty, setDirty] = useState(false);
  const [confirmBack, setConfirmBack] = useState(false);
  const [section, setSection] = useState<KnowledgeSection>("general");
  const [nextSection, setNextSection] = useState<KnowledgeSection | null>(null);
  const [configPending, setConfigPending] = useState(false);
  const sectionMeta = knowledgeSections.find((entry) => entry.id === section)!;
  const filtered = useMemo(() => filterKnowledgeBases(bases, deferredSearch, filter === "favorites"), [bases, deferredSearch, filter]);
  const pages = Math.max(1, Math.ceil(filtered.length / knowledgePageSize));
  const safePage = Math.min(page, pages - 1);
  const visible = filtered.slice(safePage * knowledgePageSize, (safePage + 1) * knowledgePageSize);

  const mutation = useMutation({
    mutationFn: async (action: Mutation): Promise<KnowledgeBase | null> => {
      switch (action.kind) {
        case "create": return commandData(commands.createKnowledgeBase(action.value));
        case "update": return commandData(commands.updateKnowledgeBase(action.value));
        case "rename": return commandData(commands.renameKnowledgeBase({ knowledgeBaseId: action.id, name: action.name }));
        case "favorite": return commandData(commands.setKnowledgeBaseFavorite({ knowledgeBaseId: action.id, favorite: action.favorite }));
        case "delete": await commandData(commands.deleteKnowledgeBase({ knowledgeBaseId: action.id })); return null;
      }
    },
    onSuccess: (result, action) => {
      client.setQueryData<KnowledgeBase[]>(knowledgeQueryKey, (previous = []) => {
        const id = action.kind === "create" || action.kind === "update" ? action.value.knowledgeBaseId : action.id;
        const next = previous.filter((base) => base.id !== id);
        if (result) next.push(result);
        return next.sort((a, b) => b.updatedAt.localeCompare(a.updatedAt) || a.id.localeCompare(b.id));
      });
      if (action.kind === "create") { setCreating(false); setSection("general"); setSelectedId(result!.id); setDirty(false); }
      if (action.kind === "update") setDirty(false);
      if (action.kind === "rename") setRenameTarget(null);
      if (action.kind === "delete") {
        setDeleteTarget(null);
        if (selectedId === action.id) { setSelectedId(null); setDirty(false); }
        client.removeQueries({ queryKey: ["knowledge", "cover", action.id] });
      }
      if (action.kind === "create" || action.kind === "update" || action.kind === "rename") {
        showSaveSuccessToast(action.kind === "create" ? "知识库已创建" : "知识库已保存");
      }
    },
    onError: (error) => toast.error("知识库操作失败", { description: knowledgeErrorMessage(error) }),
  });
  const pending = mutation.isPending || configPending;

  function open(base: KnowledgeBase) { setDirty(false); setSection("general"); setSelectedId(base.id); }
  function navigateSection(value: KnowledgeSection) {
    if (value === section || pending) return;
    if (dirty) { setNextSection(value); setConfirmBack(true); } else { setDirty(false); setSection(value); }
  }
  function back() { setNextSection(null); if (dirty) setConfirmBack(true); else setSelectedId(null); }
  // Event handlers consume rejections; mutation state and Toast own the feedback.
  async function run(action: Mutation) { try { await mutation.mutateAsync(action); } catch { /* shown by onError */ } }

  return (
    <section className="knowledge-page" aria-label="知识库">
      {selected ? (
        <div className="knowledge-detail">
          <aside className="knowledge-navigation" aria-label="知识库配置">
            <Button className="settings-action knowledge-back" disabled={pending} onClick={back}><ArrowLeft size={15} aria-hidden="true" />返回知识库</Button>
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
              <Button className="settings-action settings-action--delete" disabled={pending} onClick={() => setDeleteTarget(selected)}><Trash2 size={15} aria-hidden="true" />删除知识库</Button>
            </header>
            {section === "general" ? <KnowledgeBaseForm key={`${selected.id}:${selected.updatedAt}`} base={selected} pending={pending} onDirtyChange={setDirty} onSave={async (value) => { await mutation.mutateAsync({ kind: "update", value }); }} /> : <KnowledgeConfiguration key={`${selected.id}:${section}`} id={selected.id} section={section} onDirtyChange={setDirty} onPendingChange={setConfigPending} />}
            <dl className="knowledge-dates"><dt>创建时间</dt><dd>{new Date(selected.createdAt).toLocaleString()}</dd><dt>更新时间</dt><dd>{new Date(selected.updatedAt).toLocaleString()}</dd></dl>
          </div>
        </div>
      ) : (
        <>
          <header className="knowledge-toolbar">
            <label className="search-field knowledge-search"><Search size={16} aria-hidden="true" /><input aria-label="搜索知识库" placeholder="搜索知识库名称或描述" maxLength={200} value={search} onChange={(event) => { setSearch(event.target.value); setPage(0); }} /></label>
            <ToggleGroup type="single" value={filter} onValueChange={(value) => { if (value) { setFilter(value); setPage(0); } }} aria-label="知识库筛选">
              <ToggleGroupItem value="all">全部</ToggleGroupItem><ToggleGroupItem value="favorites"><Star size={14} aria-hidden="true" />收藏</ToggleGroupItem>
            </ToggleGroup>
            <Button className="settings-action settings-action--primary" disabled={pending || query.isPending || query.isError || bases.length >= 256} onClick={() => setCreating(true)}><Plus size={15} aria-hidden="true" />新建知识库</Button>
          </header>
          <div className="knowledge-list">
            {query.isPending ? <p className="knowledge-empty" role="status">正在读取知识库…</p> : query.isError ? (
              <div className="knowledge-empty" role="alert"><p>{knowledgeErrorMessage(query.error)}</p><Button className="settings-action" onClick={() => void query.refetch()}>重试</Button></div>
            ) : visible.length === 0 ? (
              <div className="knowledge-empty"><BookOpen size={32} aria-hidden="true" /><h2>{search || filter === "favorites" ? "没有符合条件的知识库" : "还没有知识库"}</h2><p>{search || filter === "favorites" ? "调整搜索条件，或切换到全部知识库。" : "新建知识库，设置名称、描述与封面。"}</p></div>
            ) : (
              <div className="knowledge-grid">
                {visible.map((base) => (
                  <Card className="knowledge-card" key={base.id}>
                    <button className="knowledge-card-open" type="button" disabled={pending} aria-label={`打开知识库：${base.name}`} onClick={() => open(base)}>
                      <KnowledgeCover base={base} /><h3 title={base.name}>{base.name}</h3><p>{base.description || "暂无描述"}</p>
                    </button>
                    <div className="knowledge-card-actions">
                      <button type="button" className="knowledge-icon-button" disabled={pending} aria-label={base.favorite ? `取消收藏：${base.name}` : `收藏：${base.name}`} aria-pressed={base.favorite} onClick={() => void run({ kind: "favorite", id: base.id, favorite: !base.favorite })}><Star size={16} fill={base.favorite ? "currentColor" : "none"} aria-hidden="true" /></button>
                      <DropdownMenu><DropdownMenuTrigger asChild><button type="button" className="knowledge-icon-button" disabled={pending} aria-label={`更多操作：${base.name}`}><MoreHorizontal size={17} aria-hidden="true" /></button></DropdownMenuTrigger>
                        <DropdownMenuContent align="end">
                          <DropdownMenuItem onSelect={() => open(base)}><Eye size={15} aria-hidden="true" />详情</DropdownMenuItem>
                          <DropdownMenuItem onSelect={() => { setRenameTarget(base); setRenameValue(base.name); }}><Pencil size={15} aria-hidden="true" />重命名</DropdownMenuItem>
                          <DropdownMenuItem onSelect={() => open(base)}><SlidersHorizontal size={15} aria-hidden="true" />编辑</DropdownMenuItem>
                          <DropdownMenuSeparator />
                          <DropdownMenuItem variant="destructive" onSelect={() => setDeleteTarget(base)}><Trash2 size={15} aria-hidden="true" />删除</DropdownMenuItem>
                        </DropdownMenuContent>
                      </DropdownMenu>
                    </div>
                    <span className="knowledge-card-date">更新于 {new Date(base.updatedAt).toLocaleDateString()}</span>
                  </Card>
                ))}
              </div>
            )}
          </div>
          {!query.isPending && !query.isError && <nav className="knowledge-pagination" aria-label="知识库分页"><span>{filtered.length} 个知识库 · {safePage + 1} / {pages}</span><Button className="settings-action" aria-label="上一页" disabled={safePage === 0} onClick={() => setPage(safePage - 1)}><ChevronLeft size={15} aria-hidden="true" /></Button><Button className="settings-action" aria-label="下一页" disabled={safePage + 1 >= pages} onClick={() => setPage(safePage + 1)}><ChevronRight size={15} aria-hidden="true" /></Button></nav>}
        </>
      )}
      <Dialog.Root open={creating} onOpenChange={(value) => { if (!pending) setCreating(value); }}>
        <Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content workspace-dialog knowledge-dialog" onInteractOutside={(event) => event.preventDefault()} onEscapeKeyDown={(event) => { if (pending) event.preventDefault(); }}>
          <Dialog.Title>新建知识库</Dialog.Title><Dialog.Description>填写基本信息，创建后可进入知识库管理。</Dialog.Description>
          {creating && <KnowledgeBaseForm dialog pending={pending} onCancel={() => setCreating(false)} onSave={async (value) => { await mutation.mutateAsync({ kind: "create", value }); }} />}
        </Dialog.Content></Dialog.Portal>
      </Dialog.Root>
      <Dialog.Root open={renameTarget !== null} onOpenChange={(value) => { if (!value && !pending) setRenameTarget(null); }}>
        <Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content dialog-content--small workspace-dialog" onEscapeKeyDown={(event) => { if (pending) event.preventDefault(); }} onInteractOutside={(event) => event.preventDefault()}>
          <Dialog.Title>重命名知识库</Dialog.Title><Dialog.Description>输入新的知识库名称。</Dialog.Description>
          <form className="knowledge-form" onSubmit={(event) => { event.preventDefault(); if (renameTarget && !pending) void run({ kind: "rename", id: renameTarget.id, name: renameValue }); }}>
            <label className="knowledge-field"><span>名称</span><input autoFocus required maxLength={120} value={renameValue} disabled={pending} onChange={(event) => setRenameValue(event.target.value)} /></label>
            <div className="dialog-actions"><button type="button" className="button button--secondary" disabled={pending} onClick={() => setRenameTarget(null)}>取消</button><button type="submit" className="button button--primary" disabled={pending || !renameValue.trim()}>{pending ? "保存中…" : "保存"}</button></div>
          </form>
        </Dialog.Content></Dialog.Portal>
      </Dialog.Root>
      <ConfirmDialog open={deleteTarget !== null} title="删除知识库？" description={`将删除“${deleteTarget?.name ?? ""}”及其封面，此操作无法撤销。`} pending={pending} contentClassName="workspace-dialog" onOpenChange={(value) => { if (!value) setDeleteTarget(null); }} onConfirm={async () => { if (deleteTarget && !pending) await run({ kind: "delete", id: deleteTarget.id }); }} />
      <ConfirmDialog open={confirmBack} title="放弃未保存的更改？" description="离开当前页面会丢弃本次未保存的修改。" confirmLabel="放弃更改" onOpenChange={setConfirmBack} onConfirm={() => { setDirty(false); if (nextSection) setSection(nextSection); else setSelectedId(null); setNextSection(null); setConfirmBack(false); }} />
    </section>
  );
}
