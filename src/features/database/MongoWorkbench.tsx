import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { PageControls } from "../../components/ui/PageControls";
import * as Tabs from "../../components/ui/ResponsiveTabs";
import { useDatabaseNotice } from "./use-database-notice";
import { useWorkspaceActivity } from "../../lib/workspace-resources";
import { useEffect, useEffectEvent, useMemo, useRef, useState, type FormEvent } from "react";
import { LoaderCircle, Filter, Download, Pencil, Eye, FilePlus2, ListPlus, Plus, RefreshCw, Save, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Dialog } from "radix-ui";

import { TextCodeEditor } from "../../components/editors";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow, ConfirmDialog, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, showSaveSuccessToast } from "../../components/ui";
import { commands, type MongoDocumentMutation, type MongoDocumentPage, type MongoIndexView } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";

type Props = {
  initialCollection: string | null;
  readOnly: boolean;
  onObjectsChanged: () => void;
  connectionId: string;
  databases: string[];
  initialDatabase: string | null;
  createDatabaseOpen: boolean;
  onCreateDatabaseOpenChange: (open: boolean) => void;
  onDatabaseCreated: () => void;
  onStatus: (left: string, right: string) => void;
};

type EditorState = { kind: "insert" | "insertMany" | "edit" | "preview"; idJson?: string; key: number };
type DeleteTarget = { kind: "collection"; name: string } | { kind: "document"; idJson: string } | { kind: "index"; name: string };
type MongoTab = "documents" | "indexes";

const EMPTY_FILTER = "{\n}\n";
const DEFAULT_SORT = "{\n  \"_id\": 1\n}\n";
const EMPTY_PIPELINE = "[\n]\n";
const PAGE_SIZE = 50;

function documentId(documentJson: string): string | null {
  try {
    const value: unknown = JSON.parse(documentJson);
    if (typeof value !== "object" || value === null || Array.isArray(value) || !("_id" in value)) return null;
    return JSON.stringify(value._id);
  } catch {
    return null;
  }
}

export function MongoWorkbench({ initialCollection, readOnly, onObjectsChanged, connectionId, databases, initialDatabase, createDatabaseOpen, onCreateDatabaseOpenChange, onDatabaseCreated, onStatus }: Props) {
  const [database, setDatabase] = useState(initialDatabase ?? databases[0] ?? "");
  const [createdDatabases, setCreatedDatabases] = useState<string[]>([]);
  const [collections, setCollections] = useState<string[]>([]);
  const [collection, setCollection] = useState(initialCollection ?? "");
  const [viewNames, setViewNames] = useState<string[]>([]);
  const [showFilter, setShowFilter] = useState(false);
  const [selectedRow, setSelectedRow] = useState<number | null>(null);
  const visible = useWorkspaceActivity();
  const readonly = readOnly && collection === initialCollection || viewNames.includes(collection);
  const [newDatabaseName, setNewDatabaseName] = useState("");
  const [newDatabaseCollection, setNewDatabaseCollection] = useState("documents");
  const [filterJson, setFilterJson] = useState(EMPTY_FILTER);
  const [sortJson, setSortJson] = useState(DEFAULT_SORT);
  const [pipelineJson, setPipelineJson] = useState(EMPTY_PIPELINE);
  const [mode, setMode] = useState<"find" | "aggregate">("find");
  const [tab, setTab] = useState<MongoTab>("documents");
  const [page, setPage] = useState<MongoDocumentPage | null>(null);
  const [indexes, setIndexes] = useState<MongoIndexView[]>([]);
  const [indexKeys, setIndexKeys] = useState('{\n  "field": 1\n}');
  const [indexName, setIndexName] = useState("");
  const [uniqueIndex, setUniqueIndex] = useState(false);
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [draft, setDraft] = useState("");
  const [deleteTarget, setDeleteTarget] = useState<DeleteTarget | null>(null);
  const [pending, setPending] = useState(false);
  const [loadingCollections, setLoadingCollections] = useState(false);
  const [loadingPage, setLoadingPage] = useState(false);
  const [error, setError] = useState("");
  useDatabaseNotice(error);
  const requestRevision = useRef(0);
  const collectionRevision = useRef(0);
  const collectionsLoadKey = useRef("");

  useEffect(() => {
    if (!database) setDatabase(initialDatabase ?? databases[0] ?? "");
    else if (databases.length > 0 && !databases.includes(database) && !createdDatabases.includes(database) && database !== initialDatabase) setDatabase(databases[0] ?? "");
  }, [createdDatabases, database, databases, initialDatabase]);

  async function refreshCollections() {
    if (!database) return;
    const revision = ++collectionRevision.current;
    setLoadingCollections(true);
    setError("");
    try {
      const result = await databaseData(commands.listMongoCollections({ connectionId, database }));
      if (revision !== collectionRevision.current) return;
      const names = result.map((item) => item.name).filter((name) => !name.startsWith("system."));
      setCollections(names);
      setViewNames(result.filter((item) => item.isView).map((item) => item.name));
      setCollection((current) => names.includes(current) ? current : names.includes(initialCollection ?? "") ? initialCollection ?? "" : names[0] ?? "");
    } catch (cause) {
      if (revision === collectionRevision.current) setError(databaseError(cause));
    } finally {
      if (revision === collectionRevision.current) setLoadingCollections(false);
    }
  }

  async function loadPage(skip: number, selectedMode = mode) {
    if (!database || !collection) return;
    const revision = ++requestRevision.current;
    setLoadingPage(true);
    setError("");
    try {
      const result = selectedMode === "find"
        ? await databaseData(commands.listMongoDocuments({ connectionId, database, collection, filterJson, sortJson, skip, pageSize: PAGE_SIZE }))
        : await databaseData(commands.aggregateMongoDocuments({ connectionId, database, collection, pipelineJson, skip, pageSize: PAGE_SIZE }));
      if (revision !== requestRevision.current) return;
      setPage(result);
      onStatus(`${database}.${collection} · ${result.documentsJson.length} 文档`, `${selectedMode === "find" ? "Find" : "Aggregate"} · ${skip + 1}–${skip + result.documentsJson.length}`);
    } catch (cause) {
      if (revision === requestRevision.current) {
        const message = databaseError(cause);
        setError(message);
      }
    } finally {
      if (revision === requestRevision.current) setLoadingPage(false);
    }
  }

  async function refreshIndexes() {
    if (!database || !collection || readonly) return;
    try {
      const result = await databaseData(commands.listMongoIndexes({ connectionId, database, collection }));
      setIndexes(result);
    } catch (cause) {
      const message = databaseError(cause);
      setError(message);
    }
  }

  useEffect(() => {
    requestRevision.current += 1;
    setCollections([]);
    setCollection(initialCollection ?? "");
    setPage(null);
    setIndexes([]);
    setEditor(null);
    if (!database) onStatus("MongoDB · 未选择数据库", "");
    collectionsLoadKey.current = "";
  }, [connectionId, database]);
  const queryPending = useRef(false);
  useEffect(() => {
    requestRevision.current += 1;
    setPage(null);
    setEditor(null);
    queryPending.current = !!collection;
  }, [connectionId, database, collection]);

  const loadIfNeeded = useEffectEvent(() => {
    if (!database || !visible) return;
    const key = JSON.stringify([connectionId, database]);
    if (collectionsLoadKey.current !== key) {
      collectionsLoadKey.current = key;
      void refreshCollections();
    }
    if (collection && queryPending.current) {
      queryPending.current = false;
      void loadPage(0);
      void refreshIndexes();
    }
  });
  useEffect(() => {
    if (visible) loadIfNeeded();
  }, [connectionId, database, collection, visible]);

  useEffect(() => { if (initialCollection) setCollection(initialCollection); }, [initialCollection]);
  useEffect(() => () => { requestRevision.current += 1; collectionRevision.current += 1; }, []);
  useEffect(() => { setSelectedRow(null); }, [page]);
  const documents = useMemo(() => (visible ? page?.documentsJson ?? [] : []).map((json) => {
    const value: unknown = JSON.parse(json);
    return typeof value === "object" && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : {};
  }), [page, visible]);
  const fields = useMemo(() => [...new Set(documents.flatMap(Object.keys))].slice(0, 256), [documents]);
  const selectedDocument = selectedRow === null ? null : page?.documentsJson[selectedRow] ?? null;
  const selectedDocumentId = selectedDocument ? documentId(selectedDocument) : null;
  function startEditor(kind: EditorState["kind"], initialValue: string, idJson?: string) {
    if (readonly && kind !== "preview") return;
    setDraft(initialValue);
    setEditor({ kind, ...(idJson ? { idJson } : {}), key: Date.now() });
  }

  async function saveDocument() {
    if (!editor || editor.kind === "preview" || pending || readonly) return;
    let mutation: MongoDocumentMutation;
    try {
      const value: unknown = JSON.parse(draft);
      if (editor.kind === "insertMany") {
        if (!Array.isArray(value) || value.some((item) => typeof item !== "object" || item === null || Array.isArray(item))) throw new Error("批量插入需要 JSON 文档数组");
        mutation = { kind: "insertMany", documentsJson: draft };
      } else {
        if (typeof value !== "object" || value === null || Array.isArray(value)) throw new Error("请输入 JSON 文档对象");
        if (editor.kind === "edit") {
          if (!editor.idJson || documentId(draft) !== editor.idJson) throw new Error("更新文档必须保留原有 _id");
          mutation = { kind: "replace", idJson: editor.idJson, documentJson: draft };
        } else mutation = { kind: "insert", documentJson: draft };
      }
    } catch (cause) {
      const message = cause instanceof Error ? cause.message : "JSON 文档无效";
      setError(message);
      return;
    }
    setPending(true);
    setError("");
    try {
      await databaseData(commands.mutateMongoDocument({ connectionId, database, collection, mutation }));
      showSaveSuccessToast(editor.kind === "edit" ? "文档已更新" : editor.kind === "insertMany" ? "文档已批量插入" : "文档已插入");
      setEditor(null);
      await loadPage(page?.skip ?? 0);
    } catch (cause) {
      const message = databaseError(cause);
      setError(message);
    } finally {
      setPending(false);
    }
  }

  async function createDatabase(event: FormEvent) {
    event.preventDefault();
    const name = newDatabaseName.trim();
    const firstCollection = newDatabaseCollection.trim();
    if (!name || !firstCollection || pending) return;
    setPending(true);
    setError("");
    try {
      await databaseData(commands.mutateMongoCollection({ connectionId, database: name, collection: firstCollection, action: "create" }));
      setCreatedDatabases((current) => [...new Set([...current, name])]);
      setCollection("");
      setDatabase(name);
      setNewDatabaseName("");
      setNewDatabaseCollection("documents");
      onDatabaseCreated();
      showSaveSuccessToast("数据库和初始集合已创建");
      onCreateDatabaseOpenChange(false);
    } catch (cause) {
      const message = databaseError(cause);
      setError(message);
    } finally {
      setPending(false);
    }
  }

  async function createIndex(event: FormEvent) {
    event.preventDefault();
    if (!database || !collection || pending) return;
    setPending(true);
    setError("");
    try {
      JSON.parse(indexKeys);
      await databaseData(commands.mutateMongoIndex({ connectionId, database, collection, action: { kind: "create", keysJson: indexKeys, name: indexName.trim() || null, unique: uniqueIndex } }));
      showSaveSuccessToast("索引已创建");
      setIndexName("");
      await refreshIndexes();
    } catch (cause) {
      const message = cause instanceof Error && cause instanceof SyntaxError ? "索引键必须是有效 JSON" : databaseError(cause);
      setError(message);
    } finally {
      setPending(false);
    }
  }

  async function confirmDelete() {
    if (!deleteTarget || pending) return;
    const target = deleteTarget;
    setPending(true);
    setError("");
    try {
      if (target.kind === "collection") {
        await databaseData(commands.mutateMongoCollection({ connectionId, database, collection: target.name, action: "drop" }));
        toast.success("集合已删除");
        setDeleteTarget(null);
        await refreshCollections();
        onObjectsChanged();
      } else if (target.kind === "document") {
        await databaseData(commands.mutateMongoDocument({ connectionId, database, collection, mutation: { kind: "delete", idJson: target.idJson } }));
        toast.success("文档已删除");
        setDeleteTarget(null);
        await loadPage(page?.skip ?? 0);
      } else {
        await databaseData(commands.mutateMongoIndex({ connectionId, database, collection, action: { kind: "drop", name: target.name } }));
        toast.success("索引已删除");
        setDeleteTarget(null);
        await refreshIndexes();
      }
    } catch (cause) {
      const message = databaseError(cause);
      setError(message);
    } finally {
      setPending(false);
    }
  }

  function downloadPage() {
    if (!page) return;
    const blob = new Blob([`[\n${page.documentsJson.map((item) => `  ${item}`).join(",\n")}\n]\n`], { type: "application/json" });
    const href = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = href;
    link.download = `${database}-${collection}-page-${Math.floor((page.skip ?? 0) / PAGE_SIZE) + 1}.json`;
    link.click();
    URL.revokeObjectURL(href);
  }

  async function importDocuments(file: File | undefined) {
    if (!file || pending) return;
    try {
      const content = await file.text();
      const parsed: unknown = JSON.parse(content);
      if (!Array.isArray(parsed) || parsed.some((item) => typeof item !== "object" || item === null || Array.isArray(item))) throw new Error("导入文件必须是 JSON 文档数组");
      startEditor("insertMany", content);
    } catch (cause) {
      const message = cause instanceof Error ? cause.message : "导入文件无法读取";
      setError(message);
    }
  }

  const pageNumber = page ? Math.floor(page.skip / PAGE_SIZE) + 1 : 1;
  return <section className="mongo-workbench" aria-label="MongoDB 工作区">
    <div className="mongo-workbench__toolbar">
      <label className="field-label">数据库
        {databases.length > 0 || createdDatabases.length > 0 || database ? <Select value={database || "none"} disabled={pending} onValueChange={(value) => { if (value !== "none") { setCollection(""); setDatabase(value); } }}><SelectTrigger aria-label="MongoDB 数据库"><SelectValue placeholder="选择数据库" /></SelectTrigger><SelectContent>{[...new Set([...databases, ...createdDatabases, ...(database && !databases.includes(database) ? [database] : [])])].map((name) => <SelectItem key={name} value={name}>{name}</SelectItem>)}</SelectContent></Select> : <span className="database-muted">账号没有可见数据库</span>}
      </label>
      <label className="field-label">集合
        <Select value={collection || "none"} disabled={pending || collections.length === 0} onValueChange={(value) => { if (value !== "none") setCollection(value); }}><SelectTrigger aria-label="MongoDB 集合"><SelectValue placeholder="选择集合" /></SelectTrigger><SelectContent>{collections.map((name) => <SelectItem key={name} value={name}>{name}</SelectItem>)}</SelectContent></Select>
      </label>
      <button className="button button--secondary" disabled={!database || loadingCollections || pending} onClick={() => { void refreshCollections(); }}><RefreshCw size={15} />刷新</button>
      <span className="mongo-workbench__spacer" />

    </div>

    <Dialog.Root open={createDatabaseOpen} onOpenChange={(open) => { if (!pending) onCreateDatabaseOpenChange(open); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content database-scroll-surface database-operation-dialog">
          <div className="dialog-heading"><Dialog.Title>新建数据库</Dialog.Title><DialogCloseButton aria-label="关闭新建数据库窗口" disabled={pending} /></div>
          <Dialog.Description>MongoDB 通过创建初始集合来建立数据库。</Dialog.Description>
          <form onSubmit={(event) => { void createDatabase(event); }}>
            <fieldset className="database-operation-dialog__fields" disabled={pending}>
              <label className="field-label">数据库名称<input autoFocus required maxLength={63} value={newDatabaseName} onChange={(event) => setNewDatabaseName(event.target.value)} placeholder="数据库名称" /></label>
              <label className="field-label">初始集合<input required maxLength={120} value={newDatabaseCollection} onChange={(event) => setNewDatabaseCollection(event.target.value)} /></label>
            </fieldset>

            <div className="dialog-actions"><button className="button button--secondary" type="button" disabled={pending} onClick={() => onCreateDatabaseOpenChange(false)}>取消</button><button className="button button--primary" type="submit" disabled={!newDatabaseName.trim() || !newDatabaseCollection.trim() || pending}>{pending ? "正在创建…" : "创建"}</button></div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>


    {loadingCollections && <span className="loading-state database-loading-overlay" role="status" aria-label="正在读取集合"><LoaderCircle className="is-spinning" size={18} /></span>}
    {database && collection && <>
      <Tabs.Root value={tab} onValueChange={value => {
        if (value === "documents") setTab("documents");
        if (value === "indexes" && !readonly) { setTab("indexes"); void refreshIndexes(); }
      }}>
        <Tabs.List className="mongo-workbench__tabs" aria-label="MongoDB 视图">
          <Tabs.Trigger value="documents">文档</Tabs.Trigger>
          {!readonly && <Tabs.Trigger value="indexes">索引</Tabs.Trigger>}
        </Tabs.List>
      </Tabs.Root>

      {tab === "documents" || readonly ? <div className="mongo-workbench__documents">
        <div className="database-table-data__toolbar">
          <button className="toolbar-button" title="筛选" aria-label="筛选" aria-pressed={showFilter} onClick={() => setShowFilter((value) => !value)}><Filter size={15} /></button>
          <button className="toolbar-button" title="预览文档 JSON" aria-label="预览文档 JSON" disabled={!selectedDocument} onClick={() => { if (selectedDocument) startEditor("preview", selectedDocument); }}><Eye size={15} /></button>
          {!readonly && <><button className="toolbar-button" title="新建文档" aria-label="新建文档" disabled={pending} onClick={() => startEditor("insert", "{\n}\n")}><Plus size={15} /></button><button className="toolbar-button" title="批量插入" aria-label="批量插入" disabled={pending} onClick={() => startEditor("insertMany", "[\n  {}\n]\n")}><ListPlus size={15} /></button><label className="toolbar-button mongo-workbench__import" title="导入 JSON" aria-label="导入 JSON" role="button" tabIndex={pending ? -1 : 0} aria-disabled={pending} onKeyDown={(event) => { if (!pending && (event.key === "Enter" || event.key === " ")) { event.preventDefault(); event.currentTarget.querySelector("input")?.click(); } }}><FilePlus2 size={15} /><input type="file" accept="application/json,.json" disabled={pending} onChange={(event) => { void importDocuments(event.target.files?.[0]); event.currentTarget.value = ""; }} /></label><button className="toolbar-button database-page__edit" title="编辑选中文档" aria-label="编辑选中文档" disabled={!selectedDocumentId || pending} onClick={() => { if (selectedDocument && selectedDocumentId) startEditor("edit", selectedDocument, selectedDocumentId); }}><Pencil size={15} /></button><button className="toolbar-button database-page__delete" title="删除选中文档" aria-label="删除选中文档" disabled={!selectedDocumentId || pending} onClick={() => { if (selectedDocumentId) setDeleteTarget({ kind: "document", idJson: selectedDocumentId }); }}><Trash2 size={15} /></button></>}
          <button className="toolbar-button" title="导出当前页" aria-label="导出当前页" disabled={!page} onClick={downloadPage}><Download size={15} /></button>
          <button className="toolbar-button" title="刷新" aria-label="刷新" disabled={pending || loadingPage} onClick={() => { void loadPage(page?.skip ?? 0); }}><RefreshCw size={15} /></button>
        </div>
        {showFilter && <div className="mongo-workbench__query-mode"><div className="ui-segments" role="group" aria-label="查询方式"><button type="button" aria-pressed={mode === "find"} onClick={() => setMode("find")}>Find</button><button type="button" aria-pressed={mode === "aggregate"} onClick={() => setMode("aggregate")}>Aggregate</button></div><span className="mongo-workbench__spacer" />
          <button className="button button--secondary" disabled={pending || loadingPage} onClick={() => { void loadPage(0); }}><RefreshCw size={15} />执行</button>
        </div>}
        {showFilter && (mode === "find" ? <div className="mongo-workbench__query-fields">
          <div><strong>Filter · Extended JSON</strong><TextCodeEditor key={`${connectionId}:${database}:${collection}:filter`} ariaLabel="MongoDB Filter JSON" fileName="filter.json" initialValue={filterJson} onChange={setFilterJson} onSave={() => { void loadPage(0, "find"); }} /></div>
          <div><strong>Sort · Extended JSON</strong><TextCodeEditor key={`${connectionId}:${database}:${collection}:sort`} ariaLabel="MongoDB Sort JSON" fileName="sort.json" initialValue={sortJson} onChange={setSortJson} onSave={() => { void loadPage(0, "find"); }} /></div>
        </div> : <div className="mongo-workbench__pipeline"><strong>Aggregation pipeline · JSON</strong><TextCodeEditor key={`${connectionId}:${database}:${collection}:pipeline`} ariaLabel="MongoDB aggregation pipeline JSON" fileName="pipeline.json" initialValue={pipelineJson} onChange={setPipelineJson} onSave={() => { void loadPage(0, "aggregate"); }} /></div>)}

        <div className="mongo-workbench__results" aria-live="polite">
          <Table className="mongo-workbench__table"><TableHeader><TableRow><TableHead>#</TableHead>{fields.map((field) => <TableHead key={field}>{field}</TableHead>)}</TableRow></TableHeader><TableBody>{documents.map((document, index) => <TableRow key={`${page?.skip}:${index}`} data-state={selectedRow === index ? "selected" : undefined} tabIndex={0} onClick={() => setSelectedRow(index)} onKeyDown={(event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); setSelectedRow(index); } }} onDoubleClick={() => { const json = page?.documentsJson[index], id = json ? documentId(json) : null; if (json) startEditor(readonly || !id ? "preview" : "edit", json, id ?? undefined); }}><TableCell>{(page?.skip ?? 0) + index + 1}</TableCell>{fields.map((field) => { const value = document[field], text = value === undefined ? "" : typeof value === "string" ? value.slice(0, 4096) : JSON.stringify(value)?.slice(0, 4096); return <TableCell key={field} title={text}>{text}</TableCell>; })}</TableRow>)}</TableBody></Table>
          {new Set(documents.flatMap(Object.keys)).size > fields.length && <p className="mongo-workbench__message">字段超过 256 列，选择文档后可预览完整 JSON。</p>}
          {!loadingPage && page?.documentsJson.length === 0 && <p className="mongo-workbench__message">没有匹配的文档。</p>}
        </div>
        <div className="mongo-workbench__pagebar"><span>{loadingPage ? "正在读取…" : page ? `${page.documentsJson.length} 条 · 第 ${pageNumber} 页${page.hasMore ? " · 有下一页" : ""}` : "尚无结果"}</span><span className="mongo-workbench__spacer" />
          <PageControls
            previous={{ disabled: !page || page.skip === 0 || loadingPage, onClick: () => { void loadPage(Math.max(0, (page?.skip ?? 0) - PAGE_SIZE)); } }}
            next={{ disabled: !page?.hasMore || loadingPage, onClick: () => { void loadPage((page?.skip ?? 0) + PAGE_SIZE); } }}
          />
        </div>
        {editor && <section className="mongo-workbench__editor" aria-label={editor.kind === "preview" ? "预览 MongoDB 文档" : editor.kind === "edit" ? "编辑 MongoDB 文档" : "插入 MongoDB 文档"}>
          <div className="mongo-workbench__editor-heading"><strong>{editor.kind === "preview" ? "预览文档 JSON" : editor.kind === "edit" ? "编辑文档" : editor.kind === "insertMany" ? "批量插入文档" : "插入文档"}</strong><span className="mongo-workbench__spacer" /><button type="button" className="button button--secondary" disabled={pending} onClick={() => setEditor(null)}>{editor.kind === "preview" ? "关闭" : "取消"}</button>{editor.kind !== "preview" && <button type="button" className="button button--primary" disabled={pending} onClick={() => { void saveDocument(); }}><Save size={15} />{pending ? "保存中…" : "保存"}</button>}</div>
          <TextCodeEditor readOnly={editor.kind === "preview" || pending} maxLength={1024 * 1024} key={`mongo-editor:${editor.key}`} ariaLabel="MongoDB 文档 JSON" fileName="document.json" initialValue={draft} onChange={setDraft} onSave={() => { void saveDocument(); }} />
        </section>}
      </div> : <div className="mongo-workbench__indexes">
        <form className="mongo-workbench__index-form" onSubmit={(event) => { void createIndex(event); }}>
          <label className="field-label">索引键（JSON）<textarea value={indexKeys} onChange={(event) => setIndexKeys(event.target.value)} rows={3} disabled={pending} /></label>
          <label className="field-label">名称（可选）<input maxLength={128} value={indexName} onChange={(event) => setIndexName(event.target.value)} disabled={pending} /></label>
          <label className="mongo-workbench__unique"><input type="checkbox" checked={uniqueIndex} onChange={(event) => setUniqueIndex(event.target.checked)} disabled={pending} />唯一索引</label>
          <button className="button button--primary" type="submit" disabled={pending}><Plus size={15} />创建索引</button>
        </form>
        <div className="mongo-workbench__index-list">{indexes.map((index) => <article key={index.name}>
          <div><strong>{index.name}</strong><pre>{index.definitionJson}</pre></div>
          {index.name !== "_id_" && <button className="button mongo-workbench__delete" disabled={pending} onClick={() => setDeleteTarget({ kind: "index", name: index.name })}><Trash2 size={15} />删除</button>}
        </article>)}{indexes.length === 0 && <p className="mongo-workbench__message">此集合没有索引。</p>}</div>
      </div>}
    </>}

    <ConfirmDialog open={deleteTarget !== null} title={deleteTarget?.kind === "collection" ? "删除集合" : deleteTarget?.kind === "document" ? "删除文档" : "删除索引"} description={deleteTarget?.kind === "collection" ? `将永久删除集合“${deleteTarget.name}”及其中的全部文档。` : deleteTarget?.kind === "document" ? "将按当前结果中保存的 _id 删除这条文档。" : `将删除索引“${deleteTarget?.kind === "index" ? deleteTarget.name : ""}”。`} confirmLabel="删除" pending={pending} onOpenChange={(open) => { if (!open) setDeleteTarget(null); }} onConfirm={confirmDelete} />
  </section>;
}
