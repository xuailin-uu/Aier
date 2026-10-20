import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Collapsible } from "radix-ui";
import { ChevronRight, Database, Table2, Play, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { commands, type DatabaseObject, type DatabaseObjectKind, type DatabaseObjectPage } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";

type Entry = { page: DatabaseObjectPage; loaded: number };
type Props = { connectionId: string; databases: string[]; onQuery: (database: string, table?: string) => void };
const groups: [DatabaseObjectKind, string][] = [["columns", "字段"], ["indexes", "索引"], ["foreignKeys", "外键"]];
const key = (database: string, table: string | null, kind: DatabaseObjectKind) => JSON.stringify([database, table, kind]);

export function ObjectBrowser({ connectionId, databases, onQuery }: Props) {
  const client = useQueryClient();
  const cacheKey = useMemo(() => ["database-object-cache", connectionId, crypto.randomUUID()] as const, [connectionId]);
  const { data: cachedPages } = useQuery<Record<string, Entry>>({ queryKey: cacheKey, queryFn: skipToken, initialData: () => ({}), gcTime: 0, structuralSharing: false });
  const pages = cachedPages ?? {};
  const setPages = (next: Record<string, Entry>) => { client.setQueryData(cacheKey, next); };
  const pagesRef = useRef(pages); pagesRef.current = pages;
  const [expanded, setExpanded] = useState(new Set<string>());
  const expandedRef = useRef(expanded); expandedRef.current = expanded;
  const [pending, setPending] = useState<string | null>(null);
  const loading = useRef(false);
  const alive = useRef(true);
  const revision = useRef(0);
  useEffect(() => { alive.current = true; return () => { alive.current = false; revision.current += 1; client.removeQueries({ queryKey: cacheKey }); }; }, [client, cacheKey]);
  async function load(database: string, table: string | null, kind: DatabaseObjectKind, more = false) {
    const id = key(database, table, kind), old = pagesRef.current[id];
    if (!more && old && Date.now() - old.loaded < 60_000) return;
    if (loading.current) return;
    loading.current = true;
    const generation = revision.current;
    setPending(id);
    try {
      const offset = more ? old?.page.objects.length ?? 0 : 0;
      const requestKey = [...cacheKey, "request", database, table, kind, offset];
      let result: DatabaseObjectPage;
      try { result = await client.fetchQuery({ queryKey: requestKey, queryFn: () => databaseData(commands.loadDatabaseObjects({ connectionId, database, table, kind, offset })), retry: false, gcTime: 0 }); }
      finally { client.removeQueries({ queryKey: requestKey, exact: true }); }
      if (!alive.current || generation !== revision.current) return;
      const next = { ...pagesRef.current, [id]: { loaded: Date.now(), page: { ...result, objects: more && old ? [...old.page.objects, ...result.objects] : result.objects } } };
      const count = Object.values(next).reduce((size, entry) => size + entry.page.objects.length, 0);
      const charged = JSON.stringify(next).length * 2 + count * 512 + Object.keys(next).length * 384;
      if (count > 2000 || charged > 2 * 1024 * 1024) { toast.warning("对象缓存达到 2000 项或 2 MiB 上限，请刷新对象树后缩小展开范围。"); return; }
      pagesRef.current = next; setPages(next);
    } catch (error) { if (alive.current) toast.error(databaseError(error)); }
    finally { loading.current = false; if (alive.current && generation === revision.current) setPending(null); }
  }
  function toggle(id: string, open: boolean) { const old = expandedRef.current; if (open && !old.has(id) && old.size >= 256) { toast.warning("展开项达到 256 个上限，请收起部分对象或刷新对象树。"); return false; } const next = new Set(old); if (open) next.add(id); else next.delete(id); expandedRef.current = next; setExpanded(next); return true; }
  function expand(id: string, database: string, table: string | null, kind: DatabaseObjectKind, open: boolean) {
    const cached = pagesRef.current[key(database, table, kind)];
    if (open && loading.current && (!cached || Date.now() - cached.loaded >= 60_000)) { toast.info("正在读取另一层对象，请稍后展开。"); return; }
    if (!toggle(id, open)) return; if (open) void load(database, table, kind);
  }
  function more(database: string, table: string | null, kind: DatabaseObjectKind) {
    const id = key(database, table, kind);
    return <>{pending === id && <p role="status">正在读取…</p>}{pages[id]?.page.hasMore && <button className="button button--secondary" disabled={pending !== null} onClick={() => { void load(database, table, kind, true); }}>加载后 200 项</button>}</>;
  }
  return <div className="database-objects" aria-label="数据库对象">
    <div className="database-page__toolbar"><strong>对象</strong><button className="icon-button" aria-label="刷新对象树" disabled={pending !== null} onClick={() => { revision.current += 1; pagesRef.current = {}; setPages({}); expandedRef.current = new Set(); setExpanded(expandedRef.current); }}><RefreshCw size={14} /></button></div>
    {databases.length === 0 && <p className="database-muted">当前显示范围没有数据库。</p>}
    {databases.map((database) => {
      const databaseKey = key(database, null, "tables");
      return <Collapsible.Root key={database} open={expanded.has(databaseKey)} onOpenChange={(open) => expand(databaseKey, database, null, "tables", open)}>
        <div className="database-objects__line"><Collapsible.Trigger className="database-objects__trigger"><ChevronRight size={12} /><Database size={14} /><span>{database}</span></Collapsible.Trigger><button className="icon-button" aria-label={`在 ${database} 新建查询`} onClick={() => onQuery(database)}><Play size={13} /></button></div>
        <Collapsible.Content className="database-objects__branch">
          <DatabaseTables tables={pages[databaseKey]?.page.objects ?? []}>{(table) => {
            const tableKey = JSON.stringify([database, table.name]);
            return <Collapsible.Root open={expanded.has(tableKey)} onOpenChange={(open) => toggle(tableKey, open)}>
              <div className="database-objects__line"><Collapsible.Trigger className="database-objects__trigger"><ChevronRight size={12} /><Table2 size={14} /><span>{table.name}</span></Collapsible.Trigger><button className="icon-button" aria-label={`浏览表 ${database}.${table.name}`} onClick={() => onQuery(database, table.name)}><Play size={13} /></button></div>
              <Collapsible.Content className="database-objects__branch">{groups.map(([kind, label]) => {
                const groupKey = key(database, table.name, kind);
                return <Collapsible.Root key={kind} open={expanded.has(groupKey)} onOpenChange={(open) => expand(groupKey, database, table.name, kind, open)}>
                  <Collapsible.Trigger className="database-objects__trigger"><ChevronRight size={12} />{label}</Collapsible.Trigger>
                  <Collapsible.Content><ObjectDetails objects={pages[groupKey]?.page.objects ?? []} />{more(database, table.name, kind)}</Collapsible.Content>
                </Collapsible.Root>;
              })}</Collapsible.Content>
            </Collapsible.Root>;
          }}</DatabaseTables>
          {pages[databaseKey]?.page.objects.length === 0 && <p className="database-muted">没有可见表。</p>}
          {more(database, null, "tables")}
        </Collapsible.Content>
      </Collapsible.Root>;
    })}
  </div>;
}

function DatabaseTables({ tables, children }: { tables: DatabaseObject[]; children: (table: DatabaseObject) => ReactNode }) {
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: tables.length, getScrollElement: () => scroll.current, estimateSize: () => 28, getItemKey: (index) => tables[index]?.name ?? index, overscan: 4 });
  return <div className="database-objects__tables" ref={scroll} style={{ height: Math.min(320, tables.length * 28) }}><div style={{ height: virtual.getTotalSize(), position: "relative" }}>{virtual.getVirtualItems().map((item) => {
    const table = tables[item.index];
    return table ? <div key={item.key} data-index={item.index} ref={virtual.measureElement} style={{ position: "absolute", width: "100%", transform: `translateY(${item.start}px)` }}>{children(table)}</div> : null;
  })}</div></div>;
}

function ObjectDetails({ objects }: { objects: DatabaseObject[] }) {
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: objects.length, getScrollElement: () => scroll.current, estimateSize: () => 48, overscan: 3 });
  return <div ref={scroll} className="database-objects__details" style={{ height: Math.min(160, objects.length * 48) }}><ul style={{ height: virtual.getTotalSize(), position: "relative" }}>{virtual.getVirtualItems().map((item) => {
    const object = objects[item.index];
    return object ? <li key={item.key} style={{ position: "absolute", width: "100%", height: 48, transform: `translateY(${item.start}px)` }} title={object.details.join(" · ")}><strong>{object.name}</strong><small>{object.details.join(" · ")}</small></li> : null;
  })}</ul></div>;
}
