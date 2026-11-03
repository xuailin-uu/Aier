import { databaseEngines } from "./database-engines";
import { filterConnectionDatabases } from "./database-filter";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { skipToken, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import ConfigProvider from "antd/es/config-provider";
import Tree from "antd/es/tree";
import { Cable, Braces, Eye, PanelsTopLeft, ListTree, Check, ChevronRight, Columns3, Copy, Database, Download, FileUp, Folder, Link2, Palette, Pencil, Play, Plug, Plus, RefreshCw, Search, Star, Table2, TerminalSquare, Trash2, Unplug } from "lucide-react";
import { toast } from "sonner";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuSub, ContextMenuSubTrigger, ContextMenuSubContent, ContextMenuTrigger } from "../../components/ui";
import { commands, type DatabaseConnectionView, type DatabaseObjectKind, type DatabaseObjectPage } from "../../lib/ipc/bindings";
import { databasePreferenceKey, tableColors, useDatabasePreferences } from "../../stores/database-preferences";
import { databaseData, databaseError } from "./api";
import type { TableDesignCategory } from "./TableDesignDialog";

export type ObjectTarget = { connectionId: string; database: string; schema: string | null; kind: "views" | "functions" | "indexes" | "collections"; name: string | null; details: string[] };
type Entry = { connectionId: string; page: DatabaseObjectPage; loaded: number };
type TableAction = "create" | "design" | "drop" | "rename" | "copy";
type Target = { connectionId: string; database: string | null; schema: string | null; table: string | null };
type Node = {
  key: string;
  title: string;
  kind: "root" | "connection" | "database" | "schema" | "tables" | "table" | "object" | "metadata" | "detail" | "more" | "message";
  target: Target;
  objectKind: DatabaseObjectKind | null;
  children: Node[];
  isLeaf: boolean;
  selectable: boolean;
  description: string;
  details: string[];
};
type Props = {
  revision: number;
  connections: DatabaseConnectionView[];
  selectedConnectionId: string | null;
  active: boolean;
  pending: boolean;
  onObject: (action: "create" | "open" | "drop", target: ObjectTarget) => void;
  onSelectConnection: (connectionId: string, database: string | null) => void;
  onCreateConnection: () => void;
  onConnect: (connectionId: string) => Promise<void>;
  onCloseConnection: (connection: DatabaseConnectionView) => void;
  onEditConnection: (connection: DatabaseConnectionView) => void;
  onCopyConnection: (connection: DatabaseConnectionView) => void;
  onDeleteConnection: (connection: DatabaseConnectionView) => void;
  onRefresh: () => Promise<void>;
  onQuery: (connectionId: string, database?: string, table?: string, schema?: string) => void;
  onDesignTable: (connectionId: string, database: string, table: string, schema?: string, category?: TableDesignCategory) => void;
  onManageDatabase: (connectionId: string, action: "create" | "alter" | "drop", database?: string) => void;
  onManageTable: (connectionId: string, action: TableAction, database: string, table?: string, copyData?: boolean, schema?: string) => void;
  onRunSqlFile: (connectionId: string, database: string | null) => void;
  onCommandLine: (connectionId: string, database?: string | null) => void;
  onExport: (connectionId: string, database: string, table?: string, schema?: string) => void;
};
const rootKey = "database-connections";
const tableColorNames = { blue: "蓝色", green: "绿色", amber: "琥珀色", rose: "玫红色", purple: "紫色", gray: "灰色" };
const groups: [DatabaseObjectKind, string][] = [["columns", "字段"], ["indexes", "索引"], ["foreignKeys", "外键"]];
const states = { disconnected: "未连接", connecting: "连接中", connected: "已连接", closing: "释放中", failed: "连接失败" };
const cacheId = (target: Target, kind: DatabaseObjectKind) => JSON.stringify([target.connectionId, target.database, target.schema, target.table, kind]);
const connectionKey = (id: string) => JSON.stringify([id, "connection", null, null, null, null, ""]);
const belongsTo = (key: string, id: string) => key.startsWith("[" + JSON.stringify(id) + ",");
function node(kind: Node["kind"], title: string, target: Target, objectKind: DatabaseObjectKind | null = null, children: Node[] = [], suffix = ""): Node {
  return { key: JSON.stringify([target.connectionId, kind, target.database, target.schema, target.table, objectKind, suffix]), kind, title, target, objectKind, children, isLeaf: kind === "object" || kind === "detail" || kind === "more" || kind === "message", selectable: kind !== "more" && kind !== "message", description: "", details: [] };
}
function filterNodes(nodes: Node[], needle: string, expanded: Set<string>): Node[] {
  return nodes.flatMap((entry) => {
    const match = entry.kind !== "root" && (entry.title + " " + entry.description).toLocaleLowerCase().includes(needle);
    const children = match ? entry.children : filterNodes(entry.children, needle, expanded);
    if (!match && !children.length) return [];
    if (!match && children.length) expanded.add(entry.key);
    return [{ ...entry, children }];
  });
}

export function ObjectBrowser(props: Props) {
  const { connections, selectedConnectionId, active, pending, onSelectConnection, onQuery, onManageDatabase, onManageTable, onExport } = props;
  const preferences = useDatabasePreferences();
  const client = useQueryClient();
  const cacheKey = useMemo(() => ["database-object-cache", crypto.randomUUID()] as const, []);
  const { data: cachedPages } = useQuery<Record<string, Entry>>({ queryKey: cacheKey, queryFn: skipToken, initialData: () => ({}), gcTime: 0, structuralSharing: false });
  const pages = cachedPages ?? {};
  const pagesRef = useRef(pages);
  const connectionsRef = useRef(connections); connectionsRef.current = connections;
  const [search, setSearch] = useState("");
  const [expanded, setExpanded] = useState<string[]>(selectedConnectionId ? [connectionKey(selectedConnectionId)] : []);
  const [loaded, setLoaded] = useState<string[]>([]);
  const [selectedKey, setSelectedKey] = useState(selectedConnectionId ? connectionKey(selectedConnectionId) : "");
  const viewport = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(1);
  const alive = useRef(true);
  const generation = useRef(0);
  const connectionGenerations = useRef(new Map<string, number>());
  const [loadingKeys, setLoadingKeys] = useState<string[]>([]);
  const requests = useRef(new Map<string, Promise<void>>());
  // Disabled observers subscribe to cached lists. Only expanding a connection requests its databases.
  const databaseQueries = useQueries({ queries: connections.map((connection) => ({
    queryKey: ["connection-databases", connection.id],
    queryFn: () => databaseData(commands.listConnectionDatabases(connection.id)),
    enabled: false,
    staleTime: 60_000,
    gcTime: 60_000,
    retry: false,
  })) });
  useEffect(() => {
    alive.current = true;
    const element = viewport.current;
    const observer = new ResizeObserver(() => { if (element && element.clientHeight > 0) setHeight(element.clientHeight); });
    if (element) { setHeight(Math.max(1, element.clientHeight)); observer.observe(element); }
    return () => { alive.current = false; generation.current += 1; observer.disconnect(); client.removeQueries({ queryKey: cacheKey }); };
  }, [cacheKey, client]);
  useEffect(() => {
    setSelectedKey((current) => selectedConnectionId ? belongsTo(current, selectedConnectionId) ? current : connectionKey(selectedConnectionId) : "");
  }, [selectedConnectionId]);
  useEffect(() => {
    const connected = new Set(connections.filter((connection) => connection.state === "connected").map((connection) => connection.id));
    const next = Object.fromEntries(Object.entries(pagesRef.current).filter(([, entry]) => connected.has(entry.connectionId)));
    if (Object.keys(next).length !== Object.keys(pagesRef.current).length) {
      pagesRef.current = next; client.setQueryData(cacheKey, next);
    }
    setLoaded((current) => {
      const next = current.filter((key) => connections.some((connection) => connected.has(connection.id) && belongsTo(key, connection.id)));
      return next.length === current.length ? current : next;
    });
  }, [connections, client, cacheKey]);

  useEffect(() => {
    generation.current += 1;
    pagesRef.current = {};
    client.setQueryData(cacheKey, {});
    setLoaded([]);
  }, [props.revision, cacheKey, client]);

  async function loadObjects(target: Target, kind: DatabaseObjectKind, more = false) {
    const id = cacheId(target, kind), old = pagesRef.current[id];
    if (!more && old && Date.now() - old.loaded < 60_000) return;
    const requestKey = [...cacheKey, "request", id, more ? old?.page.objects.length ?? 0 : 0];
    try {
      const result = await client.fetchQuery({ queryKey: requestKey, queryFn: () => databaseData(commands.loadDatabaseObjects({ ...target, database: target.database ?? "", kind, offset: more ? old?.page.objects.length ?? 0 : 0 })), retry: false, gcTime: 0 });
      return { id, entry: { connectionId: target.connectionId, loaded: Date.now(), page: { ...result, objects: more && old ? [...old.page.objects, ...result.objects] : result.objects } } };
    } finally { client.removeQueries({ queryKey: requestKey, exact: true }); }
  }
  function loadNode(entry: Node, more = false): Promise<void> {
    const requestId = entry.key + (more ? ":more" : "");
    const existing = requests.current.get(requestId);
    if (existing) return existing;
    if (!active) return Promise.resolve();
    if (requests.current.size >= 2) { toast.info("正在读取其他对象，请稍后展开。"); return Promise.reject(new Error("database tree busy")); }
    const phase = generation.current;
    const connectionPhase = connectionGenerations.current.get(entry.target.connectionId) ?? 0;
    const valid = () => alive.current && phase === generation.current && connectionPhase === (connectionGenerations.current.get(entry.target.connectionId) ?? 0) && (entry.kind === "root" || entry.kind === "connection" || connectionsRef.current.some((connection) => connection.id === entry.target.connectionId && connection.state === "connected"));
    const request = (async () => {
      if (entry.kind === "connection") {
        const connection = connections.find((value) => value.id === entry.target.connectionId);
        if (!connection || connection.state === "closing") return;
        if (connection.state !== "connected") await props.onConnect(connection.id);
        await client.fetchQuery({ queryKey: ["connection-databases", connection.id], queryFn: () => databaseData(commands.listConnectionDatabases(connection.id)), staleTime: 60_000, gcTime: 60_000, retry: false });
      } else if (entry.objectKind && (entry.kind === "tables" || entry.kind === "metadata" || entry.kind === "more" || entry.kind === "database")) {
        const result = await loadObjects(entry.target, entry.objectKind, more);
        if (!valid() || !connectionsRef.current.some((connection) => connection.id === entry.target.connectionId && connection.state === "connected")) throw new Error("对象树已刷新");
        if (result) {
          const next = { ...pagesRef.current, [result.id]: result.entry };
          const entries = Object.values(next).filter((value) => value.connectionId === entry.target.connectionId);
          const count = entries.reduce((size, value) => size + value.page.objects.length, 0);
          if (count > 2000 || JSON.stringify(entries).length * 2 + count * 512 + entries.length * 384 > 2 * 1024 * 1024) throw new Error("对象缓存达到 2000 项或 2 MiB 上限，请刷新连接后缩小展开范围。");
          pagesRef.current = next; client.setQueryData(cacheKey, next);
        }
      }
      if (!valid()) throw new Error("对象树已刷新");
    })().catch((error: unknown) => { if (valid()) toast.error(databaseError(error)); throw error; }).finally(() => { requests.current.delete(requestId); if (alive.current) setLoadingKeys((current) => current.filter((key) => key !== requestId)); });
    requests.current.set(requestId, request); setLoadingKeys((current) => [...current, requestId]);
    return request;
  }
  async function refreshConnection(id?: string) {
    if (id) connectionGenerations.current.set(id, (connectionGenerations.current.get(id) ?? 0) + 1);
    else generation.current += 1;
    setSelectedKey(id ? connectionKey(id) : selectedConnectionId ? connectionKey(selectedConnectionId) : "");
    const next = id ? Object.fromEntries(Object.entries(pagesRef.current).filter(([, entry]) => entry.connectionId !== id)) : {};
    pagesRef.current = next; client.setQueryData(cacheKey, next);
    setExpanded((current) => current.filter((key) => id ? !belongsTo(key, id) : false));
    setLoaded((current) => id ? current.filter((key) => !belongsTo(key, id)) : []);
    await client.invalidateQueries({ queryKey: id ? ["connection-databases", id] : ["connection-databases"] });
    await props.onRefresh();
  }
  function appendPage(children: Node[], target: Target, kind: DatabaseObjectKind) {
    const page = pages[cacheId(target, kind)]?.page;
    if (page?.hasMore) children.push(node("more", "加载后 200 项", target, kind));
    else if (page && !children.length) children.push(node("message", "没有可见对象", target, kind));
    return children;
  }
  function tableGroup(target: Target): Node {
    const tables = pages[cacheId(target, "tables")]?.page.objects ?? [];
    const children = tables.map((table) => {
      const tableTarget = { ...target, table: table.name };
      const groupsNodes = groups.map(([kind, title]) => {
        const details = (pages[cacheId(tableTarget, kind)]?.page.objects ?? []).map((object) => ({ ...node("detail", object.name, tableTarget, kind, [], object.name), description: object.details.join(" · ") }));
        return node("metadata", title, tableTarget, kind, appendPage(details, tableTarget, kind));
      });
      return node("table", table.name, tableTarget, null, groupsNodes);
    });
    return node("tables", "表", target, "tables", appendPage(children, target, "tables"));
  }
  function objectGroup(target: Target, kind: ObjectTarget["kind"], title: string): Node {
    const children = (pages[cacheId(target, kind)]?.page.objects ?? []).map((object) => ({
      ...node("object", object.name, { ...target, table: object.name }, kind), details: object.details,
    }));
    return node("tables", title, target, kind, appendPage(children, target, kind));
  }
  function databaseGroups(target: Target, engine: DatabaseConnectionView["config"]["engine"]): Node[] {
    if (engine === "mongoDb") return [objectGroup(target, "collections", "集合"), objectGroup(target, "views", "视图"), objectGroup(target, "functions", "函数")];
    return [tableGroup(target), objectGroup(target, "views", "视图"), engine === "sqlite" ? objectGroup(target, "indexes", "索引") : objectGroup(target, "functions", "函数")];
  }
  function objectTarget(entry: Node): ObjectTarget | null {
    if (!entry.target.database || !entry.objectKind || !["views", "functions", "indexes", "collections"].includes(entry.objectKind)) return null;
    return { connectionId: entry.target.connectionId, database: entry.target.database, schema: entry.target.schema, kind: entry.objectKind as ObjectTarget["kind"], name: entry.kind === "object" ? entry.target.table : null, details: entry.details };
  }
  const data = connections.map((connection, index) => {
    const target: Target = { connectionId: connection.id, database: null, schema: null, table: null };
    const query = databaseQueries[index];
    const names = connection.state === "connected" ? filterConnectionDatabases(connection.config, query?.data ?? []) : [];
    const children = names.map((name) => {
      const databaseTarget = { ...target, database: name };
      if (connection.config.engine === "redis") return { ...node("database", name, databaseTarget), isLeaf: true };
      if (connection.config.engine !== "postgresql") return node("database", name, databaseTarget, null, databaseGroups(databaseTarget, connection.config.engine));
      const schemas = (pages[cacheId(databaseTarget, "schemas")]?.page.objects ?? []).map((schema) => {
        const schemaTarget = { ...databaseTarget, schema: schema.name };
        return node("schema", schema.name, schemaTarget, null, databaseGroups(schemaTarget, connection.config.engine));
      });
      return node("database", name, databaseTarget, "schemas", appendPage(schemas, databaseTarget, "schemas"));
    });
    if (connection.state === "connected" && query?.data && !children.length) children.push({ ...node("message", "没有可见数据库", target), description: "" });
    if (query?.error) children.push({ ...node("message", "数据库读取失败，请右键刷新连接", target), description: databaseError(query.error) });
    return { ...node("connection", connection.config.name, target, null, children), description: states[connection.state] + " · " + connection.config.host + (connection.lastErrorCode ? " · " + connection.lastErrorCode : "") };
  });
  const root = { ...node("root", "我的连接", { connectionId: "", database: null, schema: null, table: null }, null, data), key: rootKey, selectable: false, isLeaf: !data.length };
  const searchExpanded = new Set<string>();
  const treeData = search.trim() ? filterNodes(data, search.trim().toLocaleLowerCase(), searchExpanded) : data;
  const expandedKeys = [...new Set([...expanded, ...searchExpanded])];
  function select(entry: Node) {
    if (!entry.selectable || !entry.target.connectionId) return;
    setSelectedKey(entry.key); onSelectConnection(entry.target.connectionId, entry.target.database);
  }
  function open(entry: Node) {
    select(entry);
    if (entry.kind === "object") { const target = objectTarget(entry); if (target) props.onObject("open", target); }
    else if (entry.kind === "table") onQuery(entry.target.connectionId, entry.target.database ?? undefined, entry.target.table ?? undefined, entry.target.schema ?? undefined);
    else if ((entry.kind === "metadata" || entry.kind === "detail") && entry.target.database && entry.target.table && (entry.objectKind === "columns" || entry.objectKind === "indexes" || entry.objectKind === "foreignKeys")) {
      props.onDesignTable(entry.target.connectionId, entry.target.database, entry.target.table, entry.target.schema ?? undefined, entry.objectKind);
    } else if (entry.kind === "connection") {
      setExpanded((current) => [...new Set([...current, entry.key])]);
      void loadNode(entry).then(() => { if (alive.current) setLoaded((current) => [...new Set([...current, entry.key])]); }).catch(() => undefined);
    } else if (!entry.isLeaf && entry.kind !== "root") {
      const opening = !expanded.includes(entry.key);
      setExpanded((current) => opening ? [...new Set([...current, entry.key])] : current.filter((key) => key !== entry.key));
      if (opening) void loadNode(entry).then(() => { if (alive.current) setLoaded((current) => [...new Set([...current, entry.key])]); }).catch(() => undefined);
    }
  }
  async function copyName(value: string) {
    try { await navigator.clipboard.writeText(value); toast.success("名称已复制"); }
    catch { toast.error("无法写入剪贴板"); }
  }
  function title(entry: Node) {
    const { connectionId, database, schema, table } = entry.target;
    const connection = connections.find((value) => value.id === connectionId);
    const Icon = entry.kind === "root" ? Cable : entry.kind === "connection" ? Plug : entry.kind === "database" ? Database : entry.kind === "schema" ? Folder : entry.objectKind === "functions" ? Braces : entry.objectKind === "views" ? PanelsTopLeft : entry.objectKind === "indexes" ? ListTree : entry.kind === "tables" || entry.kind === "table" || entry.objectKind === "collections" ? Table2 : entry.objectKind === "foreignKeys" ? Link2 : Columns3;
    const preferenceKey = database ? databasePreferenceKey(connectionId, database, schema, table) : null;
    const favorite = entry.kind === "database" && preferenceKey !== null && preferences.favorites.includes(preferenceKey);
    const objectCount = entry.kind === "tables" && entry.objectKind ? pages[cacheId(entry.target, entry.objectKind)]?.page.total : null;
    const tableColor = entry.kind === "table" && preferenceKey ? preferences.tableColors[preferenceKey] : undefined;
    const content = <span className="database-tree__title" data-table-color={tableColor} data-kind={entry.kind} data-object-kind={entry.objectKind ?? undefined} data-connected={connection?.state === "connected"} title={entry.kind === "table" ? entry.title + " · 双击查看表内容" : entry.title + (entry.description ? " · " + entry.description : "")}>{entry.kind === "connection" && connection ? <img className="database-tree__engine-icon" src={databaseEngines[connection.config.engine].icon} width={16} height={16} alt="" aria-hidden="true" /> : <Icon size={16} aria-hidden="true" />}<span>{entry.title}</span>{favorite && <Star size={14} role="img" aria-label="已收藏" className="database-tree__favorite" />}{objectCount != null && <small className="database-tree__count" aria-label="对象数量">{objectCount}</small>}{entry.kind === "connection" && connection && connection.state !== "connected" && connection.state !== "disconnected" && <small role="status">{states[connection.state]}</small>}</span>;
    if (entry.kind === "message") return <span className="database-tree__message" title={entry.description}>{entry.title}</span>;
    if (entry.kind === "more") return <button type="button" className="database-tree__more" disabled={pending || loadingKeys.includes(entry.key + ":more")} onClick={(event) => { event.stopPropagation(); void loadNode(entry, true).catch(() => undefined); }}>{loadingKeys.includes(entry.key + ":more") ? "正在读取…" : entry.title}</button>;
    let menu: ReactNode = null;
    const connected = connection?.state === "connected";
    const canCreateDatabase = connection?.config.engine === "mySql" || connection?.config.engine === "mongoDb";
    if (entry.kind === "root") menu = <><ContextMenuItem onSelect={props.onCreateConnection}><Plus size={14} />新建连接</ContextMenuItem><ContextMenuItem disabled={pending} onSelect={() => { void refreshConnection().catch((error: unknown) => toast.error(databaseError(error))); }}><RefreshCw size={14} />刷新连接</ContextMenuItem></>;
    else if (entry.kind === "connection" && connection) menu = <>
      {connected ? <ContextMenuItem disabled={pending} onSelect={() => props.onCloseConnection(connection)}><Unplug size={14} />关闭连接</ContextMenuItem> : <ContextMenuItem disabled={pending || connection.state === "connecting" || connection.state === "closing"} onSelect={() => open(entry)}><Plug size={14} />连接</ContextMenuItem>}
      <ContextMenuItem disabled={!connected || pending || connection.config.engine === "redis" || connection.config.engine === "mongoDb"} onSelect={() => onQuery(connectionId)}><Play size={14} />新建查询</ContextMenuItem>
      <ContextMenuItem disabled={!connected || pending || connection.config.engine === "redis" || connection.config.engine === "mongoDb"} onSelect={() => props.onRunSqlFile(connectionId, null)}><FileUp size={14} />运行 SQL 文件</ContextMenuItem>
      <ContextMenuItem disabled={pending} onSelect={() => props.onCommandLine(connectionId, null)}><TerminalSquare size={14} />命令行界面</ContextMenuItem>
      {canCreateDatabase && <ContextMenuItem disabled={!connected || pending} onSelect={() => onManageDatabase(connectionId, "create")}><Plus size={14} />新建数据库</ContextMenuItem>}
      <ContextMenuSeparator />
      <ContextMenuItem disabled={pending} onSelect={() => props.onEditConnection(connection)}><Pencil size={14} />编辑连接</ContextMenuItem>
      <ContextMenuItem disabled={pending} onSelect={() => props.onCopyConnection(connection)}><Copy size={14} />复制连接</ContextMenuItem>
      <ContextMenuItem disabled={pending} onSelect={() => { void refreshConnection(connectionId).catch((error: unknown) => toast.error(databaseError(error))); }}><RefreshCw size={14} />刷新连接</ContextMenuItem>
      <ContextMenuSeparator /><ContextMenuItem disabled={pending} variant="destructive" onSelect={() => props.onDeleteConnection(connection)}><Trash2 size={14} />删除连接</ContextMenuItem>
    </>;
    else if (entry.kind === "object" || entry.kind === "tables" && entry.objectKind !== "tables") {
      const target = objectTarget(entry);
      const label = entry.objectKind === "views" ? "视图" : entry.objectKind === "functions" ? "函数" : entry.objectKind === "collections" ? "集合" : "索引";
      if (target) menu = <>
        {entry.kind === "object" && <ContextMenuItem disabled={!connected || pending} onSelect={() => props.onObject("open", target)}><Eye size={14} />{target.kind === "indexes" ? "设计表索引" : target.kind === "functions" ? "预览定义" : "查看内容"}</ContextMenuItem>}
        <ContextMenuItem disabled={!connected || pending} onSelect={() => props.onObject("create", { ...target, name: null, details: [] })}><Plus size={14} />新建{label}</ContextMenuItem>
        {entry.kind === "object" && <ContextMenuItem disabled={!connected || pending} variant="destructive" onSelect={() => props.onObject("drop", target)}><Trash2 size={14} />删除{label}</ContextMenuItem>}
      </>;
    }
    else if (entry.kind === "database" && connection?.config.engine === "mongoDb" && database) menu = <>
      {(["collections", "views", "functions"] as const).map((kind) => <ContextMenuItem key={kind} disabled={!connected || pending} onSelect={() => props.onObject("create", { connectionId, database, schema, kind, name: null, details: [] })}><Plus size={14} />新建{{ collections: "集合", views: "视图", functions: "函数" }[kind]}</ContextMenuItem>)}
      <ContextMenuItem onSelect={() => onManageDatabase(connectionId, "create")}><Plus size={14} />新建数据库</ContextMenuItem>
    </>;
    else if (entry.kind === "table" && database && table) menu = <>
      <ContextMenuItem onSelect={() => open(entry)}><Table2 size={14} />查看表内容</ContextMenuItem>
      <ContextMenuItem onSelect={() => props.onDesignTable(connectionId, database, table, schema ?? undefined)}><Pencil size={14} />设计表</ContextMenuItem>
      <ContextMenuItem onSelect={() => onManageTable(connectionId, "rename", database, table, false, schema ?? undefined)}><Pencil size={14} />重命名</ContextMenuItem>
      <ContextMenuItem onSelect={() => onManageTable(connectionId, "copy", database, table, false, schema ?? undefined)}><Copy size={14} />复制表</ContextMenuItem>
      <ContextMenuItem onSelect={() => onExport(connectionId, database, table, schema ?? undefined)}><Download size={14} />导出表</ContextMenuItem>
      <ContextMenuSeparator /><ContextMenuItem variant="destructive" onSelect={() => onManageTable(connectionId, "drop", database, table, false, schema ?? undefined)}><Trash2 size={14} />删除表</ContextMenuItem>
    </>;
    else if (database && connection && connection.config.engine !== "redis" && connection.config.engine !== "mongoDb" && (entry.kind === "database" || entry.kind === "schema" || entry.kind === "tables")) menu = <>
      {entry.kind === "database" && <ContextMenuItem onSelect={() => props.onRunSqlFile(connectionId, database)}><FileUp size={14} />运行 SQL 文件</ContextMenuItem>}
      <ContextMenuItem onSelect={() => onQuery(connectionId, database, undefined, schema ?? undefined)}><Play size={14} />新建查询</ContextMenuItem>
      {(connection.config.engine !== "postgresql" || schema) && <ContextMenuItem onSelect={() => onManageTable(connectionId, "create", database, undefined, false, schema ?? undefined)}><Plus size={14} />新建表</ContextMenuItem>}
      {(connection.config.engine !== "postgresql" || schema) && <>
        <ContextMenuItem onSelect={() => props.onObject("create", { connectionId, database, schema, kind: "views", name: null, details: [] })}><Plus size={14} />新建视图</ContextMenuItem>
        <ContextMenuItem onSelect={() => props.onObject("create", { connectionId, database, schema, kind: connection.config.engine === "sqlite" ? "indexes" : "functions", name: null, details: [] })}><Plus size={14} />新建{connection.config.engine === "sqlite" ? "索引" : "函数"}</ContextMenuItem>
      </>}
      {entry.kind === "database" && canCreateDatabase && <ContextMenuItem onSelect={() => onManageDatabase(connectionId, "create")}><Plus size={14} />新建数据库</ContextMenuItem>}
      <ContextMenuItem onSelect={() => onExport(connectionId, database, undefined, schema ?? undefined)}><Download size={14} />{schema ? "导出 Schema" : "导出数据库"}</ContextMenuItem>
      {entry.kind === "database" && connection.config.engine === "mySql" && <><ContextMenuSeparator /><ContextMenuItem onSelect={() => onManageDatabase(connectionId, "alter", database)}><Pencil size={14} />编辑数据库属性</ContextMenuItem><ContextMenuItem variant="destructive" onSelect={() => onManageDatabase(connectionId, "drop", database)}><Trash2 size={14} />删除数据库</ContextMenuItem></>}
    </>;
    if (entry.kind === "database" && database) menu = <>{menu}{menu && <ContextMenuSeparator />}<ContextMenuItem disabled={pending} onSelect={() => props.onCommandLine(connectionId, database)}><TerminalSquare size={14} />命令行界面</ContextMenuItem></>;
    const copies = entry.kind === "database" && database ? <ContextMenuItem onSelect={() => { void copyName(database); }}><Copy size={14} />复制数据库名</ContextMenuItem>
      : entry.kind === "table" && table ? <><ContextMenuItem onSelect={() => { void copyName(table); }}><Copy size={14} />复制表名</ContextMenuItem><ContextMenuItem onSelect={() => { void copyName([database, schema, table].filter(Boolean).join(".")); }}><Copy size={14} />复制完整表名</ContextMenuItem></>
      : entry.kind === "schema" && schema ? <ContextMenuItem onSelect={() => { void copyName(schema); }}><Copy size={14} />复制 Schema 名</ContextMenuItem> : null;
    if (copies) menu = <>{menu}{menu && <ContextMenuSeparator />}{copies}</>;
    if (entry.kind === "database" && preferenceKey) menu = <>{menu}<ContextMenuSeparator /><ContextMenuItem onSelect={() => preferences.toggleFavorite(preferenceKey)}><Star size={14} />{favorite ? "取消收藏" : "收藏"}</ContextMenuItem></>;
    if (entry.kind === "table" && preferenceKey) menu = <>{menu}<ContextMenuSeparator /><ContextMenuSub><ContextMenuSubTrigger><Palette size={14} />颜色</ContextMenuSubTrigger><ContextMenuSubContent className="database-object-menu" aria-label="表列表背景颜色"><ContextMenuItem aria-label={tableColor ? "恢复默认颜色" : "默认颜色，当前颜色"} onSelect={() => preferences.setTableColor(preferenceKey, null)}>恢复默认{!tableColor && <Check size={14} className="database-tree__color-check" />}</ContextMenuItem><ContextMenuSeparator />{tableColors.map((color) => <ContextMenuItem key={color} aria-label={`${tableColorNames[color]}${tableColor === color ? "，当前颜色" : ""}`} onSelect={() => preferences.setTableColor(preferenceKey, color)}><span className="database-tree__color-swatch" data-table-color={color} aria-hidden="true" />{tableColorNames[color]}{tableColor === color && <Check size={14} className="database-tree__color-check" />}</ContextMenuItem>)}</ContextMenuSubContent></ContextMenuSub></>;

    return menu ? <ContextMenu><ContextMenuTrigger asChild>{content}</ContextMenuTrigger><ContextMenuContent className="database-object-menu">{menu}</ContextMenuContent></ContextMenu> : content;
  }
  return <div className="database-objects">
    <div className="database-tree__toolbar">
      <label className="search-field database-tree__search"><Search size={14} aria-hidden="true" /><input type="search" aria-label="搜索连接、数据库和已加载对象" placeholder="搜索连接或对象" title="搜索连接、数据库及已加载对象" value={search} onChange={(event) => setSearch(event.target.value)} onKeyDown={(event) => { if (event.key === "Escape") setSearch(""); }} /></label>
      <button type="button" className="icon-button" aria-label="新建连接" title="新建连接" disabled={pending} onClick={props.onCreateConnection}><Plus size={16} /></button>
      <button type="button" className="icon-button" aria-label="命令行界面" title="命令行界面" disabled={pending || !selectedConnectionId} onClick={() => { if (selectedConnectionId) props.onCommandLine(selectedConnectionId); }}><TerminalSquare size={16} /></button>
    </div>
    <div className="database-tree__heading">{title(root)}<button type="button" className="icon-button" aria-label="刷新连接树" title="刷新连接树" disabled={pending} onClick={() => { void refreshConnection().catch((error: unknown) => toast.error(databaseError(error))); }}><RefreshCw size={15} /></button></div>
    <div className="database-tree" ref={viewport}>
      <ConfigProvider theme={{ token: { motion: false, fontSize: 13, fontFamily: "var(--font-sans)", colorText: "var(--foreground)", colorBgContainer: "var(--background)" }, components: { Tree: { titleHeight: 28, indentSize: 16, nodeHoverBg: "var(--database-tree-hover)", nodeSelectedBg: "var(--database-tree-selected)", nodeSelectedColor: "var(--foreground)" } } }}>
        <Tree<Node> aria-label="数据库连接与对象树" treeData={treeData} height={height} virtual blockNode motion={null} itemHeight={28} expandedKeys={expandedKeys} loadedKeys={loaded} selectedKeys={selectedKey ? [selectedKey] : []} loadData={loadNode} onLoad={(keys) => setLoaded(keys.map(String))} onExpand={(keys, info) => {
          if (keys.length > 256) { toast.warning("展开项达到 256 个上限，请先收起部分对象。"); return; }
          setExpanded(keys.map(String));
          const cached = info.node.objectKind ? pagesRef.current[cacheId(info.node.target, info.node.objectKind)] : undefined;
          if (info.expanded && (info.node.kind === "connection" || (cached && Date.now() - cached.loaded >= 60_000))) void loadNode(info.node).catch(() => undefined);
        }} onSelect={(_, info) => select(info.node)} onRightClick={({ node: entry }) => select(entry)} onDoubleClick={(_, entry) => open(entry)} onKeyDown={(event) => {
          if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
          const target = viewport.current?.querySelector<HTMLElement>(".ant-tree-treenode-active .database-tree__title") ?? viewport.current?.querySelector<HTMLElement>(".ant-tree-node-selected .database-tree__title");
          if (target) { event.preventDefault(); const bounds = target.getBoundingClientRect(); target.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: bounds.left, clientY: bounds.bottom })); }
        }} titleRender={title} switcherIcon={({ expanded: isExpanded }) => <ChevronRight size={13} className="database-tree__chevron" data-expanded={isExpanded} aria-hidden="true" />} />
      </ConfigProvider>
      {search.trim() && !treeData.length && <p className="database-tree__empty">没有匹配的连接或已加载对象。</p>}
      {!connections.length && <p className="database-tree__empty">点击顶部 + 新建连接。</p>}
    </div>
  </div>;
}
