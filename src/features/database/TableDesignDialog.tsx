import { CopyButton } from "../../components/ui";
import { useDatabaseNotice } from "./use-database-notice";
import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Dialog, Tabs } from "radix-ui";
import { DndContext, PointerSensor, closestCenter, useSensor, useSensors, type DragEndEvent } from "@dnd-kit/core";
import { SortableContext, arrayMove, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { Eye, GripVertical, LoaderCircle, Minus, Plus, Save, Undo2, Trash2, X } from "lucide-react";
import { toast } from "sonner";

import { ContextMenu, ContextMenuTrigger, ContextMenuContent, ContextMenuItem, ContextMenuSub, ContextMenuSubTrigger, ContextMenuSubContent, Table, TableHeader, TableBody, TableRow, TableHead, TableCell, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, showSaveSuccessToast } from "../../components/ui";
import {
  commands,
  type DatabaseForeignKeyAction,
  type DatabaseTableColumnDesign,
  type DatabaseTableDefault,
  type DatabaseTableDesign,
  type DatabaseTableForeignKeyDesign,
  type DatabaseTableIndexDesign,
  type DatabaseTableOperation,
  type DatabaseTableOperationPreview,
  type DatabaseTableSchema,
  type DatabaseEngine,
} from "../../lib/ipc/bindings";
import { databaseData, databaseError, databaseErrorCode } from "./api";

export type TableDesignCategory = "general" | "columns" | "indexes" | "foreignKeys";
export type TableDesignState = { dirty: boolean; busy: boolean };

type Action = "create" | "design" | "drop" | "rename" | "copy";
type Props = {
  connectionId: string;
  engine: DatabaseEngine;
  schema: string | null;
  database: string;
  action: Action;
  table: string | null;
  copyData?: boolean;
  presentation?: "dialog" | "tab";
  category?: TableDesignCategory;
  onCategoryChange?: (category: TableDesignCategory) => void;
  onStateChange?: (state: TableDesignState) => void;
  onClose: () => void;
  onComplete: (action: Action, database: string, table: string) => void;
};

const mysqlDataTypes = ["tinyint", "smallint", "mediumint", "int", "bigint", "decimal", "float", "double", "char", "varchar", "binary", "varbinary", "tinytext", "text", "mediumtext", "longtext", "tinyblob", "blob", "mediumblob", "longblob", "bit", "enum", "set", "date", "datetime", "timestamp", "time", "year", "json", "geometry", "point", "linestring", "polygon"];
const postgresDataTypes = ["smallint", "integer", "bigint", "numeric", "real", "double precision", "boolean", "text", "varchar", "char", "bytea", "date", "time", "timestamp", "timestamptz", "uuid", "json", "jsonb"];
const sqliteDataTypes = ["integer", "real", "text", "blob", "numeric", "varchar", "char", "decimal", "boolean", "date", "datetime", "json", "jsonb"];
const dataTypes = (engine: DatabaseEngine) => engine === "postgresql" ? postgresDataTypes : engine === "sqlite" ? sqliteDataTypes : mysqlDataTypes;
const keyActions: DatabaseForeignKeyAction[] = ["RESTRICT", "CASCADE", "SET_NULL", "NO_ACTION"];
const blankColumn = (index: number, engine: DatabaseEngine): DatabaseTableColumnDesign => ({ sourceName: null, name: `column_${index + 1}`, dataType: engine === "sqlite" ? "text" : "varchar", enumValues: [], length: engine === "sqlite" ? null : 80, scale: null, unsigned: false, nullable: true, autoIncrement: false, primaryKeyOrder: null, default: { type: "none" }, comment: "", generatedExpression: null, generatedStored: false });
const initialDesign = (engine: DatabaseEngine): DatabaseTableDesign => engine === "postgresql"
  ? ({ engine: "PostgreSQL", characterSet: "", collation: "", comment: "", columns: [{ ...blankColumn(0, engine), name: "id", dataType: "integer", length: null, nullable: false, autoIncrement: true, primaryKeyOrder: 1 }], indexes: [], foreignKeys: [] })
  : engine === "sqlite"
    ? ({ engine: "SQLite", characterSet: "UTF-8", collation: "BINARY", comment: "", columns: [{ ...blankColumn(0, engine), name: "id", dataType: "integer", length: null, nullable: false, autoIncrement: true, primaryKeyOrder: 1 }], indexes: [], foreignKeys: [] })
    : ({ engine: "InnoDB", characterSet: "utf8mb4", collation: "utf8mb4_0900_ai_ci", comment: "", columns: [{ ...blankColumn(0, engine), name: "id", dataType: "int", length: null, nullable: false, autoIncrement: true, primaryKeyOrder: 1 }], indexes: [], foreignKeys: [] });

function cloneDesign(value: DatabaseTableDesign): DatabaseTableDesign {
  return structuredClone(value);
}

function splitNames(value: string) {
  return value.split(",").map((name) => name.trim()).filter(Boolean);
}

function newIndex(columns: string[] = []): DatabaseTableIndexDesign {
  return { name: `idx_${columns[0] ?? "new"}`, kind: "normal", method: "BTREE", columns: columns.map((column) => ({ column, prefixLength: null })), comment: "" };
}

function newForeignKey(database: string, schema: string | null, columns: string[] = []): DatabaseTableForeignKeyDesign {
  return { name: `fk_${columns[0] ?? "new"}`, columns, referencedDatabase: database, referencedSchema: schema, referencedTable: "", referencedColumns: [], onDelete: "RESTRICT", onUpdate: "RESTRICT" };
}

// Match the backend identifier budgets without splitting a Unicode code point.
function copyTableName(source: string, engine: DatabaseEngine, index: bigint) {
  const suffix = `_copy${index}`;
  const encoder = new TextEncoder();
  const budget = (engine === "postgresql" ? 63 : 64) - suffix.length;
  let prefix = "", length = 0;
  for (const character of source) {
    const size = engine === "postgresql" ? encoder.encode(character).length : 1;
    if (length + size > budget) break;
    prefix += character; length += size;
  }
  return prefix + suffix;
}

async function nextCopyTableName(connectionId: string, database: string, schema: string | null, table: string, engine: DatabaseEngine, current: () => boolean) {
  let highest = 0n;
  const normalize = (name: string) => engine === "postgresql" ? name : name.toLowerCase();
  // Scan one metadata page at a time; keep only the highest suffix, not the table list.
  for (let offset = 0; offset <= 100_000; offset += 200) {
    if (!current()) return null;
    const page = await databaseData(commands.loadDatabaseObjects({ connectionId, database, schema, table: null, kind: "tables", offset }));
    for (const object of page.objects) {
      const suffix = /_copy([1-9][0-9]*)$/i.exec(object.name);
      if (!suffix?.[1]) continue;
      const index = BigInt(suffix[1]);
      if (index > highest && normalize(object.name) === normalize(copyTableName(table, engine, index))) highest = index;
    }
    if (!page.hasMore) return copyTableName(table, engine, highest + 1n);
  }
  throw new Error("表列表超出元数据分页范围，请填写目标表名称。");
}

export function TableDesignDialog({ connectionId, engine, schema, database, action, table, copyData: initialCopyData = false, presentation = "dialog", category: controlledCategory, onCategoryChange, onStateChange, onClose, onComplete }: Props) {
  const postgres = engine === "postgresql";
  const sqlite = engine === "sqlite";
  const [tableName, setTableName] = useState(action === "create" ? "" : table ?? "");
  const [newName, setNewName] = useState(() => action === "copy" ? copyTableName(table ?? "", engine, 1n) : "");
  const [localCategory, setLocalCategory] = useState<TableDesignCategory>(action === "create" ? "general" : "columns");
  const category = controlledCategory ?? localCategory;
  const [copyData, setCopyData] = useState(initialCopyData);
  const [schemaHash, setSchemaHash] = useState("");
  const [design, setDesign] = useState<DatabaseTableDesign>(() => initialDesign(engine));
  const [baseline, setBaseline] = useState(() => JSON.stringify(initialDesign(engine)));
  const [columnKeys, setColumnKeys] = useState<string[]>(() => initialDesign(engine).columns.map(() => crypto.randomUUID()));
  const [selectedColumnId, setSelectedColumnId] = useState<string | null>(null);
  const [selectedIndexPosition, setSelectedIndexPosition] = useState<number | null>(null);
  const [selectedKeyPosition, setSelectedKeyPosition] = useState<number | null>(null);
  const savedDesign = useRef(initialDesign(engine));
  const [sqlPreviewOpen, setSqlPreviewOpen] = useState(false);
  const [preview, setPreview] = useState<DatabaseTableOperationPreview | null>(null);
  const [pending, setPending] = useState<"load" | "preview" | "execute" | null>(action === "create" ? null : "load");
  const [error, setError] = useState("");
  useDatabaseNotice(error);
  const mounted = useRef(true);
  const generation = useRef(0);
  const schemaRequests = useRef(new Map<string, Promise<DatabaseTableSchema>>());
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 5 } }));
  const editable = action === "create" || action === "design";
  const dirty = editable && (JSON.stringify(design) !== baseline || action === "create" && tableName !== "");
  const selectedColumnIndex = selectedColumnId === null ? -1 : columnKeys.indexOf(selectedColumnId);
  const selectedColumn = design.columns[selectedColumnIndex];
  const selectedIndex = selectedIndexPosition === null ? undefined : design.indexes[selectedIndexPosition];
  const selectedKey = selectedKeyPosition === null ? undefined : design.foreignKeys[selectedKeyPosition];
  const characterOptions = useQuery({
    queryKey: ["database-character-options", connectionId, design.characterSet],
    queryFn: () => databaseData(commands.loadDatabaseOperationOptions({ connectionId, database: null, characterSet: design.characterSet })),
    enabled: editable && !postgres && !sqlite && category === "general" && (action === "create" || !!schemaHash) && pending === null,
    staleTime: 60_000, gcTime: 60_000, retry: false,
  });
  useEffect(() => {
    const defaultCollation = characterOptions.data?.collations[0];
    if (!design.collation && defaultCollation) setDesign((current) => ({ ...current, collation: defaultCollation }));
  }, [characterOptions.data, design.collation]);
  const stateCallback = useRef(onStateChange); stateCallback.current = onStateChange;
  useEffect(() => { stateCallback.current?.({ dirty, busy: pending !== null }); }, [dirty, pending]);
  const title = { create: "新建表", design: "设计表", drop: "删除表", rename: "重命名表", copy: "复制表" }[action];

  const loadSchema = useCallback(() => {
    const request = { connectionId, database, schema, table: table ?? "" };
    const key = JSON.stringify(request);
    const existing = schemaRequests.current.get(key);
    if (existing) return existing;

    const pendingRequest = databaseData(commands.loadDatabaseTableSchema(request));
    schemaRequests.current.set(key, pendingRequest);
    const release = () => {
      if (schemaRequests.current.get(key) === pendingRequest) schemaRequests.current.delete(key);
    };
    void pendingRequest.then(release, release);
    return pendingRequest;
  }, [connectionId, database, schema, table]);

  const readSchema = useCallback((request: number) => {
    void loadSchema()
      .then(async (loaded) => {
        if (!mounted.current || request !== generation.current) return;
        setTableName(loaded.table);
        setSchemaHash(loaded.schemaHash);
        setDesign(cloneDesign(loaded.design));
        setBaseline(JSON.stringify(loaded.design));
        savedDesign.current = cloneDesign(loaded.design);
        setColumnKeys(loaded.design.columns.map(() => crypto.randomUUID())); setSelectedColumnId(null); setSelectedIndexPosition(null); setSelectedKeyPosition(null);
        if (action === "copy") {
          const name = await nextCopyTableName(connectionId, database, schema, table ?? "", engine, () => mounted.current && request === generation.current);
          if (!name || !mounted.current || request !== generation.current) return;
          setNewName(name);
        }
      })
      .catch((cause: unknown) => {
        if (mounted.current && request === generation.current) setError(databaseError(cause));
      })
      .finally(() => {
        if (mounted.current && request === generation.current) setPending(null);
      });
  }, [loadSchema, action, connectionId, database, schema, table, engine]);

  const retrySchema = useCallback(() => {
    const request = ++generation.current;
    setPending("load");
    setError("");
    readSchema(request);
  }, [readSchema]);

  useEffect(() => {
    mounted.current = true;
    if (action === "create") return () => { mounted.current = false; };
    const request = ++generation.current;
    setPending("load");
    setError("");
    readSchema(request);
    return () => { mounted.current = false; generation.current += 1; };
  }, [action, readSchema]);

  function changeDesign(next: (current: DatabaseTableDesign) => DatabaseTableDesign) {
    setDesign((current) => next(cloneDesign(current)));
    setPreview(null);
    setError("");
  }

  function makeOperation(): DatabaseTableOperation {
    if (action === "create") return { type: "create", database, table: tableName, design };
    if (action === "design") return { type: "alter", database, table: table ?? "", expectedSchemaHash: schemaHash, design };
    if (action === "drop") return { type: "drop", database, table: table ?? "", expectedSchemaHash: schemaHash };
    if (action === "rename") return { type: "rename", database, table: table ?? "", newTable: newName, expectedSchemaHash: schemaHash };
    return { type: "copy", database, sourceTable: table ?? "", targetTable: newName, expectedSchemaHash: schemaHash, copyData };
  }

  function notifyNoChanges() {
    setError(""); setPreview(null); setSqlPreviewOpen(false);
    toast.info("表结构没有需要应用的更改");
  }

  function operationError(cause: unknown) {
    if (!mounted.current) return;
    if (databaseErrorCode(cause) === "database.no_changes") notifyNoChanges();
    else setError(databaseError(cause));
  }

  async function previewOperation() {
    if (action === "design" && !dirty) { notifyNoChanges(); return; }
    if (editable) setSqlPreviewOpen(true);
    setPending("preview");
    setPreview(null);
    setError("");
    try {
      const result = await databaseData(commands.previewDatabaseTableOperation({ connectionId, schema, operation: makeOperation() }));
      if (mounted.current) {
        if (editable && !result.sql.length) notifyNoChanges();
        else setPreview(result);
      }
    } catch (cause) { operationError(cause); }
    finally { if (mounted.current) setPending(null); }
  }

  async function execute(saveDesign = false) {
    if (!saveDesign && !preview) return;
    setPending("execute");
    setError("");
    try {
      const operation = makeOperation();
      const approved = saveDesign ? await databaseData(commands.previewDatabaseTableOperation({ connectionId, schema, operation })) : preview;
      if (!approved || !mounted.current) return;
      if (saveDesign && !approved.sql.length) { notifyNoChanges(); return; }
      const result = await databaseData(commands.executeDatabaseTableOperation({ connectionId, schema, operation, confirmationToken: approved.confirmationToken }));
      if (!result.complete) toast.warning(result.warning ?? "表操作部分完成，请读取实际结构核对。");
      else if (action === "drop") toast.success(`已删除表“${result.database}.${result.table}”`);
      else if (action === "copy") showSaveSuccessToast(result.copiedRows ? `表已复制，共 ${result.copiedRows} 行` : "表结构已复制");
      else showSaveSuccessToast(action === "create" ? "表已创建" : action === "rename" ? "表已重命名" : "表结构已保存");
      if (!mounted.current) return;
      onComplete(action, result.database, result.table);
      if (presentation === "tab") {
        setPreview(null); setSchemaHash("");
        try {
          const loaded = await loadSchema();
          if (mounted.current) { setSchemaHash(loaded.schemaHash); setDesign(cloneDesign(loaded.design)); setBaseline(JSON.stringify(loaded.design)); savedDesign.current = cloneDesign(loaded.design); setColumnKeys(loaded.design.columns.map(() => crypto.randomUUID())); setSelectedColumnId(null); setSelectedIndexPosition(null); setSelectedKeyPosition(null); }
        } catch (cause) {
          if (mounted.current) setError(`操作已执行，但未能读取最新表结构：${databaseError(cause)}。请重试读取表结构。`);
        }
      }
    } catch (cause) {
      if (mounted.current) { setPreview(null); operationError(cause); }
    } finally { if (mounted.current) setPending(null); }
  }

  function insertColumn(position: number) {
    if (design.columns.length >= 256 || pending !== null) return;
    let index = design.columns.length;
    while (design.columns.some((column) => column.name === `column_${index + 1}`)) index += 1;
    const key = crypto.randomUUID();
    setColumnKeys((current) => [...current.slice(0, position), key, ...current.slice(position)]);
    changeDesign((current) => ({ ...current, columns: [...current.columns.slice(0, position), blankColumn(index, engine), ...current.columns.slice(position)] }));
    setSelectedColumnId(key);
  }

  function deleteColumn(position: number) {
    if (pending !== null) return;
    const order = design.columns[position]?.primaryKeyOrder;
    setColumnKeys((current) => current.filter((_, index) => index !== position));
    if (selectedColumnId === columnKeys[position]) setSelectedColumnId(null);
    changeDesign((current) => ({ ...current, columns: current.columns.filter((_, index) => index !== position).map((column) => ({ ...column, primaryKeyOrder: order != null && column.primaryKeyOrder != null && column.primaryKeyOrder > order ? column.primaryKeyOrder - 1 : column.primaryKeyOrder })) }));
  }

  function addIndex() {
    if (pending !== null || design.indexes.length >= 64) return;
    setSelectedIndexPosition(design.indexes.length);
    changeDesign((current) => ({ ...current, indexes: [...current.indexes, newIndex()] }));
  }
  function addForeignKey() {
    if (pending !== null || design.foreignKeys.length >= 64 || !postgres && !sqlite && design.engine !== "InnoDB") return;
    setSelectedKeyPosition(design.foreignKeys.length);
    changeDesign((current) => ({ ...current, foreignKeys: [...current.foreignKeys, newForeignKey(database, schema)] }));
  }
  function deleteIndex(position: number) {
    if (pending !== null || !design.indexes[position]) return;
    changeDesign((current) => ({ ...current, indexes: current.indexes.filter((_, index) => index !== position) }));
    setSelectedIndexPosition((current) => current === position ? null : current !== null && current > position ? current - 1 : current);
  }
  function deleteForeignKey(position: number) {
    if (pending !== null || !design.foreignKeys[position]) return;
    changeDesign((current) => ({ ...current, foreignKeys: current.foreignKeys.filter((_, index) => index !== position) }));
    setSelectedKeyPosition((current) => current === position ? null : current !== null && current > position ? current - 1 : current);
  }

  function rollbackDesign() {
    setDesign(cloneDesign(savedDesign.current));
    if (action === "create") setTableName("");
    setColumnKeys(savedDesign.current.columns.map(() => crypto.randomUUID())); setSelectedColumnId(null); setSelectedIndexPosition(null); setSelectedKeyPosition(null);
    setPreview(null); setSqlPreviewOpen(false); setError("");
  }

  function dragEnd(event: DragEndEvent) {
    if (!event.over || event.active.id === event.over.id || pending !== null) return;
    const from = columnKeys.indexOf(String(event.active.id)), to = columnKeys.indexOf(String(event.over.id));
    if (from < 0 || to < 0) return;
    setColumnKeys((current) => arrayMove(current, from, to));
    changeDesign((current) => ({ ...current, columns: arrayMove(current.columns, from, to) }));
  }

  useDatabaseNotice(characterOptions.error ? databaseError(characterOptions.error) : "");
  const ready = pending === null && (action === "create" ? !!tableName.trim() : !!schemaHash);
  const sqlPreviewDialog = <Dialog.Root open={sqlPreviewOpen} onOpenChange={setSqlPreviewOpen}>
    <Dialog.Portal><Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content database-scroll-surface database-sql-preview-dialog" aria-describedby={undefined}>
        <div className="dialog-heading"><Dialog.Title>SQL 预览</Dialog.Title><Dialog.Close className="icon-button" aria-label="关闭 SQL 预览"><X size={16} /></Dialog.Close></div>


        {preview && preview.sql.length > 0 && <pre tabIndex={0}><code>{preview.sql.join(";\n\n") + ";"}</code></pre>}
        <div className="dialog-actions"><CopyButton className="button button--secondary" text={preview?.sql.length ? preview.sql.join(";\n\n") + ";" : ""} disabled={!preview?.sql.length} idleLabel="复制" doneLabel="已复制" onCopyError={() => toast.error("无法复制 SQL，请重试")} /><Dialog.Close className="button button--secondary">关闭</Dialog.Close></div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
  const content = <>
        {pending === "load" && <span className="database-loading-overlay" role="status" aria-label="正在读取表结构"><LoaderCircle className="is-spinning" size={18} /></span>}


        {editable && <Tabs.Root orientation="horizontal" value={category} onValueChange={(value) => { const next = value as TableDesignCategory; setLocalCategory(next); onCategoryChange?.(next); }} className="database-table-designer__categories">
          <div className="database-table-designer__heading">
          <Tabs.List className="database-table-designer__navigation" aria-label="表设计分类">
            <Tabs.Trigger value="general">基本设置</Tabs.Trigger>
            <Tabs.Trigger value="columns">字段</Tabs.Trigger>
            <Tabs.Trigger value="indexes">索引</Tabs.Trigger>
            <Tabs.Trigger value="foreignKeys">外键</Tabs.Trigger>
          </Tabs.List>
          <div className="database-table-designer__toolbar" role="group" aria-label="表设计操作">
            {category === "columns" && <button type="button" className="toolbar-button" aria-label="新增字段" title="新增字段" disabled={pending !== null || design.columns.length >= 256} onClick={() => insertColumn(design.columns.length)}><Plus size={15} aria-hidden="true" /></button>}
            {category === "columns" && selectedColumn && <button type="button" className="toolbar-button" aria-label="删除字段" title="删除选中字段" disabled={pending !== null} onClick={() => deleteColumn(selectedColumnIndex)}><Minus size={15} aria-hidden="true" /></button>}
            {category === "indexes" && <button type="button" className="toolbar-button" aria-label="新增索引" title="新增索引" disabled={pending !== null || design.indexes.length >= 64} onClick={addIndex}><Plus size={15} aria-hidden="true" /></button>}
            {category === "foreignKeys" && <button type="button" className="toolbar-button" aria-label="新增外键" title="新增外键" disabled={pending !== null || design.foreignKeys.length >= 64 || !postgres && !sqlite && design.engine !== "InnoDB"} onClick={addForeignKey}><Plus size={15} aria-hidden="true" /></button>}
            {category === "indexes" && selectedIndex && selectedIndexPosition !== null && <button type="button" className="toolbar-button" aria-label="删除索引" title="删除选中索引" disabled={pending !== null} onClick={() => deleteIndex(selectedIndexPosition)}><Minus size={15} aria-hidden="true" /></button>}
            {category === "foreignKeys" && selectedKey && selectedKeyPosition !== null && <button type="button" className="toolbar-button" aria-label="删除外键" title="删除选中外键" disabled={pending !== null} onClick={() => deleteForeignKey(selectedKeyPosition)}><Minus size={15} aria-hidden="true" /></button>}
            <button type="button" className="toolbar-button" aria-label="SQL 预览" title="SQL 预览" disabled={!ready || characterOptions.isFetching} onClick={() => { void previewOperation(); }}>{pending === "preview" ? <LoaderCircle size={15} className="is-spinning" aria-hidden="true" /> : <Eye size={15} aria-hidden="true" />}</button>
            <button type="button" className="toolbar-button" aria-label="回滚" title="撤销全部未保存的设计修改" disabled={pending !== null || !dirty} onClick={rollbackDesign}><Undo2 size={15} aria-hidden="true" /></button>
            <button type="button" className="toolbar-button" aria-label={pending === "execute" ? "保存中…" : "保存"} title={pending === "execute" ? "保存中…" : "保存"} disabled={!ready || !dirty || characterOptions.isFetching || !postgres && !sqlite && !design.collation} onClick={() => { void execute(true); }}>{pending === "execute" ? <LoaderCircle size={15} className="is-spinning" aria-hidden="true" /> : <Save size={15} aria-hidden="true" />}</button>
          </div></div>
          <fieldset className="database-table-design-dialog__form" disabled={pending !== null}>
          <Tabs.Content value="general" className="database-table-designer__category">
          <div className="database-table-designer__general-form">
            {action === "create" ? <label className="field-label">表名称<input autoFocus maxLength={64} value={tableName} onChange={(event) => { setTableName(event.target.value); setPreview(null); }} /></label> : <label className="field-label">表名称<input value={tableName} readOnly disabled /></label>}
            {!postgres && !sqlite && <label className="field-label">存储引擎<Select value={design.engine} onValueChange={(value) => changeDesign((current) => ({ ...current, engine: value }))}><SelectTrigger aria-label="存储引擎"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu">{["InnoDB", "MyISAM", "MEMORY"].map((value) => <SelectItem key={value} value={value}>{value}</SelectItem>)}</SelectContent></Select></label>}
            {!postgres && !sqlite && <label className="field-label">字符集<Select value={design.characterSet} disabled={characterOptions.isFetching} onValueChange={(value) => changeDesign((current) => ({ ...current, characterSet: value, collation: "" }))}><SelectTrigger aria-label="表字符集"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu">{[...new Set([design.characterSet, ...(characterOptions.data?.characterSets ?? [])])].filter(Boolean).map((value) => <SelectItem key={value} value={value}>{value}</SelectItem>)}</SelectContent></Select></label>}
            {!postgres && !sqlite && <label className="field-label">排序规则<Select value={design.collation} disabled={characterOptions.isFetching} onValueChange={(value) => changeDesign((current) => ({ ...current, collation: value }))}><SelectTrigger aria-label="表排序规则"><SelectValue placeholder="选择排序规则" /></SelectTrigger><SelectContent className="database-select-menu">{[...new Set([design.collation, ...(characterOptions.data?.collations ?? [])])].filter(Boolean).map((value) => <SelectItem key={value} value={value}>{value}</SelectItem>)}</SelectContent></Select></label>}
            {!sqlite && <label className="field-label">表注释<input maxLength={2048} value={design.comment} onChange={(event) => changeDesign((current) => ({ ...current, comment: event.target.value }))} /></label>}
          </div>

          {characterOptions.error && <div className="database-table-designer__retry"><button className="button button--secondary" onClick={() => { void characterOptions.refetch(); }}>重新读取选项</button></div>}
          </Tabs.Content>
          <Tabs.Content value="columns" className="database-table-designer__category">
          <section className="database-table-design-dialog__section" aria-label="字段定义">
            <div className="database-table-designer__table-scroll">
              <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={dragEnd}>
                <SortableContext items={columnKeys} strategy={verticalListSortingStrategy}>
                  <Table className="database-table-designer__table" aria-label="字段定义"><TableHeader><TableRow><TableHead scope="col">排序</TableHead><TableHead scope="col">序号</TableHead><TableHead scope="col">字段名称</TableHead><TableHead scope="col">类型</TableHead><TableHead scope="col">长度 / 精度</TableHead><TableHead scope="col">小数位</TableHead><TableHead scope="col">主键序号</TableHead><TableHead scope="col">可空</TableHead>{!sqlite && <TableHead scope="col">注释</TableHead>}</TableRow></TableHeader><TableBody>
                  {design.columns.map((column, index) => <SortableColumn key={columnKeys[index]} id={columnKeys[index] ?? ""} selected={selectedColumnId === columnKeys[index]} onSelect={() => setSelectedColumnId(columnKeys[index] ?? null)} engine={engine} column={column} index={index} disabled={pending !== null} canInsert={design.columns.length < 256} onInsert={(side) => insertColumn(index + (side === "below" ? 1 : 0))} onChange={(next) => changeDesign((current) => ({ ...current, columns: current.columns.map((item, itemIndex) => itemIndex === index ? next : item) }))} onDelete={() => deleteColumn(index)} />)}
                  </TableBody></Table>
                </SortableContext>
              </DndContext>
            </div>
            {selectedColumn && <ColumnAdvancedOptions key={selectedColumnId} column={selectedColumn} engine={engine} onChange={(column) => changeDesign((current) => ({ ...current, columns: current.columns.map((item, index) => index === selectedColumnIndex ? column : item) }))} />}
          </section>
          </Tabs.Content>
          <Tabs.Content value="indexes" className="database-table-designer__category">
          <section className="database-table-design-dialog__section" aria-label="索引定义">
            <div className="database-table-designer__table-scroll"><Table className="database-table-designer__table" aria-label="索引定义"><TableHeader><TableRow><TableHead scope="col">名称</TableHead><TableHead scope="col">类型</TableHead><TableHead scope="col">字段</TableHead>{!sqlite && <TableHead scope="col">注释</TableHead>}<TableHead scope="col">访问方法</TableHead></TableRow></TableHeader><TableBody>
            {design.indexes.map((index, indexPosition) => <ContextMenu key={indexPosition}><ContextMenuTrigger asChild><TableRow className="database-table-designer__selectable-row" tabIndex={0} data-state={selectedIndexPosition === indexPosition ? "selected" : undefined} aria-selected={selectedIndexPosition === indexPosition} aria-label={`索引 ${index.name}`} onClick={() => setSelectedIndexPosition(indexPosition)} onFocus={() => setSelectedIndexPosition(indexPosition)} onContextMenu={() => setSelectedIndexPosition(indexPosition)}>
              <TableCell><label className="field-label"><span className="database-table-designer__cell-label">名称</span><input maxLength={64} value={index.name} onChange={(event) => changeDesign((current) => ({ ...current, indexes: current.indexes.map((item, itemIndex) => itemIndex === indexPosition ? { ...item, name: event.target.value } : item) }))} /></label></TableCell>
              <TableCell><label className="field-label"><span className="database-table-designer__cell-label">类型</span><Select value={index.kind} onValueChange={(kind) => changeDesign((current) => ({ ...current, indexes: current.indexes.map((item, itemIndex) => itemIndex === indexPosition ? { ...item, kind: kind as DatabaseTableIndexDesign["kind"], method: kind === "spatial" ? "RTREE" : "BTREE" } : item) }))}><SelectTrigger aria-label="索引类型"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu"><SelectItem value="normal">普通</SelectItem><SelectItem value="unique">唯一</SelectItem>{!postgres && !sqlite && <><SelectItem value="fullText">全文</SelectItem><SelectItem value="spatial">空间</SelectItem></>}</SelectContent></Select></label></TableCell>
              <TableCell><label className="field-label"><span className="database-table-designer__cell-label">字段（逗号分隔）</span><input value={index.columns.map((column) => column.column).join(", ")} onChange={(event) => changeDesign((current) => ({ ...current, indexes: current.indexes.map((item, itemIndex) => itemIndex === indexPosition ? { ...item, columns: splitNames(event.target.value).map((column) => ({ column, prefixLength: null })) } : item) }))} /></label></TableCell>
              {!sqlite && <TableCell><label className="field-label"><span className="database-table-designer__cell-label">注释</span><input maxLength={1024} value={index.comment} onChange={(event) => changeDesign((current) => ({ ...current, indexes: current.indexes.map((item, itemIndex) => itemIndex === indexPosition ? { ...item, comment: event.target.value } : item) }))} /></label></TableCell>}
              <TableCell>{index.kind === "normal" || index.kind === "unique" ? (sqlite ? <label className="field-label"><span className="database-table-designer__cell-label">访问方法</span><input value="BTREE" readOnly disabled /></label> : <label className="field-label"><span className="database-table-designer__cell-label">访问方法</span><Select value={index.method} onValueChange={(method) => changeDesign((current) => ({ ...current, indexes: current.indexes.map((item, itemIndex) => itemIndex === indexPosition ? { ...item, method } : item) }))}><SelectTrigger aria-label="索引访问方法"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu"><SelectItem value="BTREE">BTREE</SelectItem><SelectItem value="HASH">HASH</SelectItem></SelectContent></Select></label>) : "—"}</TableCell>
            </TableRow></ContextMenuTrigger><ContextMenuContent className="database-object-menu"><ContextMenuItem variant="destructive" disabled={pending !== null} onSelect={() => deleteIndex(indexPosition)}><Trash2 size={14} />删除索引</ContextMenuItem></ContextMenuContent></ContextMenu>)}
            {!design.indexes.length && <TableRow><TableCell colSpan={sqlite ? 4 : 5} className="database-table-designer__empty">暂无索引，可点击“新增索引”。</TableCell></TableRow>}
            </TableBody></Table></div>
          </section>
          </Tabs.Content>
          <Tabs.Content value="foreignKeys" className="database-table-designer__category">
          <section className="database-table-design-dialog__section" aria-label="外键定义">
            {!postgres && !sqlite && design.engine !== "InnoDB" && <p className="database-muted">当前引擎不支持外键，切换到 InnoDB 后可编辑。</p>}
            <div className="database-table-designer__table-scroll"><Table className="database-table-designer__table" aria-label="外键定义"><TableHeader><TableRow><TableHead scope="col">名称</TableHead><TableHead scope="col">本表字段</TableHead>{!sqlite && <TableHead scope="col">{postgres ? "引用 Schema" : "引用数据库"}</TableHead>}<TableHead scope="col">引用表</TableHead><TableHead scope="col">引用字段</TableHead><TableHead scope="col">删除时</TableHead><TableHead scope="col">更新时</TableHead></TableRow></TableHeader><TableBody>
            {design.foreignKeys.map((key, keyPosition) => <ContextMenu key={keyPosition}><ContextMenuTrigger asChild><TableRow className="database-table-designer__selectable-row" tabIndex={0} data-state={selectedKeyPosition === keyPosition ? "selected" : undefined} aria-selected={selectedKeyPosition === keyPosition} aria-label={`外键 ${key.name}`} onClick={() => setSelectedKeyPosition(keyPosition)} onFocus={() => setSelectedKeyPosition(keyPosition)} onContextMenu={() => setSelectedKeyPosition(keyPosition)}>
              <TableCell><label className="field-label"><span className="database-table-designer__cell-label">名称</span><input maxLength={64} value={key.name} onChange={(event) => changeDesign((current) => ({ ...current, foreignKeys: current.foreignKeys.map((item, itemIndex) => itemIndex === keyPosition ? { ...item, name: event.target.value } : item) }))} /></label></TableCell>
              <TableCell><label className="field-label"><span className="database-table-designer__cell-label">本表字段（逗号分隔）</span><input value={key.columns.join(", ")} onChange={(event) => changeDesign((current) => ({ ...current, foreignKeys: current.foreignKeys.map((item, itemIndex) => itemIndex === keyPosition ? { ...item, columns: splitNames(event.target.value) } : item) }))} /></label></TableCell>
              {postgres ? <TableCell><label className="field-label"><span className="database-table-designer__cell-label">引用 Schema</span><input maxLength={64} value={key.referencedSchema ?? schema ?? ""} onChange={(event) => changeDesign((current) => ({ ...current, foreignKeys: current.foreignKeys.map((item, itemIndex) => itemIndex === keyPosition ? { ...item, referencedSchema: event.target.value } : item) }))} /></label></TableCell> : !sqlite && <TableCell><label className="field-label"><span className="database-table-designer__cell-label">引用数据库</span><input maxLength={64} value={key.referencedDatabase} onChange={(event) => changeDesign((current) => ({ ...current, foreignKeys: current.foreignKeys.map((item, itemIndex) => itemIndex === keyPosition ? { ...item, referencedDatabase: event.target.value } : item) }))} /></label></TableCell>}
              <TableCell><label className="field-label"><span className="database-table-designer__cell-label">引用表</span><input maxLength={64} value={key.referencedTable} onChange={(event) => changeDesign((current) => ({ ...current, foreignKeys: current.foreignKeys.map((item, itemIndex) => itemIndex === keyPosition ? { ...item, referencedTable: event.target.value } : item) }))} /></label></TableCell>
              <TableCell><label className="field-label"><span className="database-table-designer__cell-label">引用字段（逗号分隔）</span><input value={key.referencedColumns.join(", ")} onChange={(event) => changeDesign((current) => ({ ...current, foreignKeys: current.foreignKeys.map((item, itemIndex) => itemIndex === keyPosition ? { ...item, referencedColumns: splitNames(event.target.value) } : item) }))} /></label></TableCell>
              <TableCell><label className="field-label"><span className="database-table-designer__cell-label">删除时</span><Select value={key.onDelete} onValueChange={(value) => changeDesign((current) => ({ ...current, foreignKeys: current.foreignKeys.map((item, itemIndex) => itemIndex === keyPosition ? { ...item, onDelete: value as DatabaseForeignKeyAction } : item) }))}><SelectTrigger aria-label="删除时动作"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu">{keyActions.map((value) => <SelectItem key={value} value={value}>{value.replace("_", " ")}</SelectItem>)}</SelectContent></Select></label></TableCell>
              <TableCell><label className="field-label"><span className="database-table-designer__cell-label">更新时</span><Select value={key.onUpdate} onValueChange={(value) => changeDesign((current) => ({ ...current, foreignKeys: current.foreignKeys.map((item, itemIndex) => itemIndex === keyPosition ? { ...item, onUpdate: value as DatabaseForeignKeyAction } : item) }))}><SelectTrigger aria-label="更新时动作"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu">{keyActions.map((value) => <SelectItem key={value} value={value}>{value.replace("_", " ")}</SelectItem>)}</SelectContent></Select></label></TableCell>
            </TableRow></ContextMenuTrigger><ContextMenuContent className="database-object-menu"><ContextMenuItem variant="destructive" disabled={pending !== null} onSelect={() => deleteForeignKey(keyPosition)}><Trash2 size={14} />删除外键</ContextMenuItem></ContextMenuContent></ContextMenu>)}
            {!design.foreignKeys.length && <TableRow><TableCell colSpan={sqlite ? 6 : 7} className="database-table-designer__empty">暂无外键，可点击“新增外键”。</TableCell></TableRow>}
            </TableBody></Table></div>
          </section>
          </Tabs.Content>
        </fieldset></Tabs.Root>}
        {(action === "rename" || action === "copy") && <fieldset className="database-table-design-dialog__form" disabled={pending !== null}>
          <label className="field-label">源表<input value={`${database}.${table ?? ""}`} readOnly disabled /></label>
          <label className="field-label">目标表名称<input autoFocus maxLength={64} value={newName} onChange={(event) => { setNewName(event.target.value); setPreview(null); setError(""); }} /></label>
          {action === "copy" && <label className="database-table-design-dialog__toggle"><input type="checkbox" checked={copyData} onChange={(event) => { setCopyData(event.target.checked); setPreview(null); }} />同时复制数据</label>}
        </fieldset>}
        {action === "drop" && <p className="database-table-design-dialog__danger-copy">将永久删除“{database}{schema ? `.${schema}` : ""}.{table}”及其所有数据。此操作不能撤销。</p>}

        {!editable && preview && <section className="database-operation-dialog__preview database-table-designer__preview" aria-label="差异 SQL 与影响"><strong>目标：{preview.database}.{preview.table}</strong><p>{preview.impact}</p><pre><code>{preview.sql.join(";\n\n")};</code></pre><p>DDL 执行可能隐式提交；复制数据可能独立失败，结果会标记实际保留状态。</p></section>}
        {!editable && <div className="dialog-actions">
          {presentation === "dialog" && <Dialog.Close className="button button--secondary" disabled={pending !== null}>取消</Dialog.Close>}
          {!schemaHash && error && pending === null && <button className="button button--primary" onClick={retrySchema}>重试读取表结构</button>}
          {!preview && <button className="button button--primary" disabled={pending !== null || !schemaHash || ((action === "rename" || action === "copy") && !newName.trim())} onClick={() => { void previewOperation(); }}>{pending === "preview" ? "正在预览…" : "预览操作"}</button>}
          {preview && <button className={`button button--${action === "drop" ? "destructive" : "primary"}`} disabled={pending !== null} onClick={() => { void execute(); }}>{pending === "execute" ? "正在执行…" : action === "drop" ? "确认删除表" : "确认执行"}</button>}
        </div>}
        {editable && action !== "create" && !schemaHash && error && pending === null && <button className="button button--secondary" onClick={retrySchema}>重试读取表结构</button>}
        {editable && sqlPreviewDialog}
  </>;
  if (presentation === "tab") return <section className="database-table-designer" aria-label={`设计表 ${database}.${table ?? ""}`}>
    {content}
  </section>;
  return <Dialog.Root open onOpenChange={(open) => { if (!open && pending === null) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className={`dialog-content database-scroll-surface database-table-design-dialog${editable ? "" : " database-table-operation-dialog"}`} aria-describedby={undefined}>
        <div className="dialog-heading"><Dialog.Title>{title}</Dialog.Title><Dialog.Close className="icon-button" aria-label="关闭表结构窗口" disabled={pending !== null}><X size={16} /></Dialog.Close></div>
        {content}
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}

function SortableColumn({ id, column, engine, index, selected, disabled, canInsert, onSelect, onInsert, onChange, onDelete }: { id: string; column: DatabaseTableColumnDesign; engine: DatabaseEngine; index: number; selected: boolean; disabled: boolean; canInsert: boolean; onSelect: () => void; onInsert: (side: "above" | "below") => void; onChange: (column: DatabaseTableColumnDesign) => void; onDelete: () => void }) {
  const postgres = engine === "postgresql";
  const sqlite = engine === "sqlite";
  const generated = column.generatedExpression !== null;
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id, disabled: disabled || generated });
  const style = { transform: CSS.Transform.toString(transform), transition, opacity: isDragging ? 0.55 : undefined };
  const dimensional = (postgres || sqlite ? ["char", "varchar"] : ["char", "varchar", "binary", "varbinary", "bit"]).includes(column.dataType);
  const decimal = ["decimal", "numeric"].includes(column.dataType);
  const temporal = !postgres && (sqlite ? ["datetime"].includes(column.dataType) : ["datetime", "timestamp", "time"].includes(column.dataType));
  function update<K extends keyof DatabaseTableColumnDesign>(key: K, value: DatabaseTableColumnDesign[K]) {
    onChange({ ...column, [key]: value });
  }
  return <ContextMenu><ContextMenuTrigger asChild><TableRow className="database-table-designer__column-row" ref={setNodeRef} style={style} tabIndex={0} data-state={selected ? "selected" : undefined} aria-selected={selected} onClick={onSelect} onFocus={onSelect} onContextMenu={onSelect} aria-label={`字段 ${column.name}`}>
    <TableCell><button className="database-table-design-dialog__drag" type="button" aria-label={`拖动字段 ${column.name}`} disabled={generated} {...attributes} {...listeners}><GripVertical size={15} /></button></TableCell>
    <TableCell>{index + 1}</TableCell>
    <TableCell><label className="field-label"><span className="database-table-designer__cell-label">字段名称</span><input disabled={generated} maxLength={64} value={column.name} onChange={(event) => update("name", event.target.value)} /></label></TableCell>
    <TableCell><label className="field-label"><span className="database-table-designer__cell-label">类型</span><Select disabled={generated} value={column.dataType} onValueChange={(value) => { const needsLength = (postgres || sqlite ? ["char", "varchar", "numeric"] : ["char", "varchar", "binary", "varbinary", "bit", "decimal", "numeric"]).includes(value); const needsScale = postgres ? value === "numeric" : sqlite ? value === "decimal" : ["decimal", "numeric", "datetime", "timestamp", "time"].includes(value); onChange({ ...column, dataType: value, enumValues: value === "enum" || value === "set" ? column.enumValues.length ? column.enumValues : ["value"] : [], length: needsLength ? column.length ?? (value === "bit" ? 1 : ["decimal", "numeric"].includes(value) ? 10 : 80) : null, scale: needsScale ? column.scale ?? 0 : null, unsigned: postgres || sqlite ? false : column.unsigned, autoIncrement: postgres ? column.autoIncrement && ["smallint", "integer", "bigint"].includes(value) : sqlite ? column.autoIncrement && value === "integer" : column.autoIncrement }); }}><SelectTrigger aria-label={`${column.name} 字段类型`}><SelectValue /></SelectTrigger><SelectContent className="database-select-menu">{dataTypes(engine).map((value) => <SelectItem key={value} value={value}>{value.toUpperCase()}</SelectItem>)}</SelectContent></Select></label></TableCell>
    <TableCell>{dimensional && <label className="field-label"><span className="database-table-designer__cell-label">长度</span><input disabled={generated} type="number" min={1} max={postgres ? 10485760 : 65535} value={column.length ?? ""} onChange={(event) => update("length", event.target.value ? Number(event.target.value) : null)} /></label>}{decimal && <label className="field-label"><span className="database-table-designer__cell-label">{postgres ? "精度" : "精度"}</span><input disabled={generated} type="number" min={0} max={postgres ? 1000 : 65} value={column.length ?? ""} onChange={(event) => update("length", event.target.value ? Number(event.target.value) : null)} /></label>}{!dimensional && !decimal && "—"}</TableCell>
    <TableCell>{decimal && <label className="field-label"><span className="database-table-designer__cell-label">小数位</span><input disabled={generated} type="number" min={0} max={postgres ? 1000 : 30} value={column.scale ?? 0} onChange={(event) => update("scale", Number(event.target.value))} /></label>}{temporal && <label className="field-label"><span className="database-table-designer__cell-label">小数精度</span><input disabled={generated} type="number" min={0} max={6} value={column.scale ?? 0} onChange={(event) => update("scale", Number(event.target.value))} /></label>}{!decimal && !temporal && "—"}</TableCell>
    <TableCell><label className="field-label"><span className="database-table-designer__cell-label">主键序号</span><input type="number" min={0} max={16} value={column.primaryKeyOrder ?? ""} onChange={(event) => update("primaryKeyOrder", event.target.value ? Number(event.target.value) : null)} /></label></TableCell>
    <TableCell><label className="database-table-design-dialog__check"><input disabled={generated} type="checkbox" checked={column.nullable} onChange={(event) => update("nullable", event.target.checked)} />可空</label></TableCell>
    {!sqlite && <TableCell><label className="field-label"><span className="database-table-designer__cell-label">注释</span><input disabled={generated} maxLength={1024} value={column.comment} onChange={(event) => update("comment", event.target.value)} /></label></TableCell>}
  </TableRow></ContextMenuTrigger><ContextMenuContent className="database-object-menu">
    <ContextMenuSub><ContextMenuSubTrigger disabled={disabled || !canInsert}><Plus size={14} />插入字段</ContextMenuSubTrigger><ContextMenuSubContent className="database-object-menu">
      <ContextMenuItem onSelect={() => onInsert("above")}>上方</ContextMenuItem><ContextMenuItem onSelect={() => onInsert("below")}>下方</ContextMenuItem>
    </ContextMenuSubContent></ContextMenuSub>
    <ContextMenuItem variant="destructive" disabled={disabled} onSelect={onDelete}><Trash2 size={14} />删除字段</ContextMenuItem>
  </ContextMenuContent></ContextMenu>;
}

function ColumnAdvancedOptions({ column, engine, onChange }: { column: DatabaseTableColumnDesign; engine: DatabaseEngine; onChange: (column: DatabaseTableColumnDesign) => void }) {
  const postgres = engine === "postgresql", sqlite = engine === "sqlite";
  const generated = column.generatedExpression !== null;
  function update<K extends keyof DatabaseTableColumnDesign>(key: K, value: DatabaseTableColumnDesign[K]) { onChange({ ...column, [key]: value }); }
  function updateDefault(value: string) {
    let next: DatabaseTableDefault;
    if (value === "__none") next = { type: "none" };
    else if (value === "__null") next = { type: "null" };
    else if (value === "__current_timestamp") next = { type: "currentTimestamp", precision: null };
    else next = { type: "literal", value };
    update("default", next);
  }
  const defaultValue = column.default.type === "literal" ? column.default.value : column.default.type === "preserve" ? "__preserve" : column.default.type === "null" ? "__null" : column.default.type === "currentTimestamp" ? "__current_timestamp" : "__none";
  return <section className="database-table-designer__field-options" aria-label={`字段 ${column.name} 的高级配置`}>
    <strong>{column.name || "未命名字段"} · 高级配置</strong>
    <div className="database-table-designer__field-options-grid">
      <label className="field-label database-table-designer__default-value">默认值<Select disabled={generated} value={defaultValue === "__preserve" ? "__none" : defaultValue.startsWith("__") ? defaultValue : "__literal"} onValueChange={(value) => { if (value === "__literal") update("default", { type: "literal", value: column.default.type === "literal" ? column.default.value : "" }); else updateDefault(value); }}><SelectTrigger aria-label={`${column.name} 默认值类型`}><SelectValue /></SelectTrigger><SelectContent className="database-select-menu"><SelectItem value="__none">无默认值</SelectItem><SelectItem value="__null">NULL</SelectItem><SelectItem value="__literal">文字值</SelectItem>{["datetime", "timestamp"].includes(column.dataType) && <SelectItem value="__current_timestamp">CURRENT_TIMESTAMP</SelectItem>}</SelectContent></Select></label>
      {column.default.type === "literal" && <label className="field-label">默认文字<input disabled={generated} maxLength={1024} value={column.default.value} onChange={(event) => update("default", { type: "literal", value: event.target.value })} /></label>}
      <label className="database-table-design-dialog__check"><input disabled={generated || sqlite && column.dataType !== "integer"} type="checkbox" checked={column.autoIncrement} onChange={(event) => update("autoIncrement", event.target.checked)} />{postgres ? "IDENTITY" : sqlite ? "AUTOINCREMENT" : "自增"}</label>
      {!postgres && !sqlite && <label className="database-table-design-dialog__check"><input disabled={generated} type="checkbox" checked={column.unsigned} onChange={(event) => update("unsigned", event.target.checked)} />UNSIGNED</label>}
      {!postgres && !sqlite && ["enum", "set"].includes(column.dataType) && <label className="field-label database-table-design-dialog__enum-values">ENUM/SET 值（每行一个）<textarea disabled={generated} maxLength={16_384} value={column.enumValues.join("\n")} onChange={(event) => update("enumValues", event.target.value.split("\n"))} /></label>}{generated && <label className="field-label database-table-design-dialog__generated">生成表达式（只读）<input readOnly value={`${column.generatedExpression} · ${column.generatedStored ? "STORED" : "VIRTUAL"}`} /></label>}
    </div>
  </section>;
}
