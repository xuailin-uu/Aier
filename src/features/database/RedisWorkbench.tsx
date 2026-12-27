import { useDatabaseNotice } from "./use-database-notice";
import { useCallback, useEffect, useEffectEvent, useRef, useState, type FormEvent } from "react";
import { useWorkspaceActivity } from "../../lib/workspace-resources";
import { useVirtualizer } from "@tanstack/react-virtual";
import { LoaderCircle, Plus, RefreshCw, Search } from "lucide-react";
import { toast } from "sonner";

import { ConfirmDialog, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import { commands, type RedisCommand, type RedisCommandResult, type RedisKeyType, type RedisKeyView } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";

type Props = {
  connectionId: string;
  databases: string[];
  initialDatabase: number | null;
  onStatus: (left: string, right: string) => void;
};

type RedisAction = RedisCommand["kind"];
type CommandForm = {
  key: string;
  field: string;
  value: string;
  cursor: string;
  count: string;
  start: string;
  end: string;
  index: string;
  score: string;
  streamId: string;
  milliseconds: string;
};

const initialForm: CommandForm = { key: "", field: "", value: "", cursor: "0", count: "50", start: "0", end: "49", index: "0", score: "0", streamId: "*", milliseconds: "60000" };
const defaultAction: Record<RedisKeyType, RedisAction> = { string: "get", hash: "hScan", list: "lRange", set: "sScan", zset: "zScan", stream: "xRange", other: "pttl" };
const actionsByType: Record<RedisKeyType, RedisAction[]> = {
  string: ["get", "set", "pttl", "expire", "persist"],
  hash: ["hScan", "hSet", "hDel", "pttl", "expire", "persist"],
  list: ["lRange", "lSet", "lPush", "rPush", "lRem", "pttl", "expire", "persist"],
  set: ["sScan", "sAdd", "sRem", "pttl", "expire", "persist"],
  zset: ["zScan", "zAdd", "zRem", "pttl", "expire", "persist"],
  stream: ["xRange", "xAdd", "xDel", "pttl", "expire", "persist"],
  other: ["pttl", "expire", "persist"],
};
const actionLabels: Record<RedisAction, string> = {
  get: "GET · 读取 String", set: "SET · 写入 String", hScan: "HSCAN · 读取 Hash", hSet: "HSET · 写入字段", hDel: "HDEL · 删除字段",
  lRange: "LRANGE · 读取 List", lSet: "LSET · 更新 List 项", lPush: "LPUSH · 左侧插入", rPush: "RPUSH · 右侧插入", lRem: "LREM · 删除 List 项",
  sScan: "SSCAN · 读取 Set", sAdd: "SADD · 添加成员", sRem: "SREM · 删除成员", zScan: "ZSCAN · 读取 ZSet", zAdd: "ZADD · 添加成员",
  zRem: "ZREM · 删除成员", xRange: "XRANGE · 读取 Stream", xAdd: "XADD · 添加消息", xDel: "XDEL · 删除消息", pttl: "PTTL · 查看剩余时间",
  expire: "PEXPIRE · 设置过期时间", persist: "PERSIST · 移除过期时间",
};
const destructiveActions = new Set<RedisAction>(["hDel", "lRem", "sRem", "zRem", "xDel"]);

function encodeBase64(value: string): string {
  const bytes = new TextEncoder().encode(value);
  let binary = "";
  for (let start = 0; start < bytes.length; start += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(start, start + 0x8000));
  }
  return btoa(binary);
}

function decodeBase64(value: string): string {
  try {
    const binary = atob(value);
    const bytes = Uint8Array.from(binary, (character) => character.charCodeAt(0));
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return `Base64: ${value}`;
  }
}

function parseInteger(value: string, label: string): number {
  if (!/^-?\d+$/.test(value)) throw new Error(`${label} 必须是整数`);
  const number = Number(value);
  if (!Number.isSafeInteger(number)) throw new Error(`${label} 超出安全整数范围`);
  return number;
}

function isDeletion(action: RedisAction): boolean {
  return destructiveActions.has(action);
}

export function RedisWorkbench({ connectionId, databases, initialDatabase, onStatus }: Props) {
  const [database, setDatabase] = useState(initialDatabase ?? Number(databases[0] ?? 0));
  const [pattern, setPattern] = useState("*");
  const [keys, setKeys] = useState<RedisKeyView[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [selected, setSelected] = useState<RedisKeyView | null>(null);
  const [creating, setCreating] = useState(false);
  const [action, setAction] = useState<RedisAction>("get");
  const [form, setForm] = useState(initialForm);
  const [base64Input, setBase64Input] = useState(false);
  const [result, setResult] = useState<RedisCommandResult | null>(null);
  const [pendingCommand, setPendingCommand] = useState<RedisCommand | null>(null);
  const [error, setError] = useState("");
  useDatabaseNotice(error);
  const [scanning, setScanning] = useState(false);
  const [executing, setExecuting] = useState(false);
  const scanRevision = useRef(0);
  const visible = useWorkspaceActivity();
  const keyScroll = useRef<HTMLDivElement>(null);
  const scrollOffset = useRef(0);
  const visibleKeys = useVirtualizer({ enabled: visible, initialOffset: () => scrollOffset.current, count: keys.length, getScrollElement: () => keyScroll.current, estimateSize: () => 32, overscan: 6 });

  useEffect(() => {
    if (!databases.length) return;
    const valid = databases.map(Number).filter((item) => Number.isInteger(item) && item >= 0 && item <= 15);
    const next = valid.includes(database) ? database : valid.includes(initialDatabase ?? -1) ? initialDatabase! : valid[0] ?? 0;
    if (next !== database) setDatabase(next);
  }, [databases, database, initialDatabase]);

  const scan = useCallback(async (cursor: string | null, reset: boolean) => {
    const revision = reset ? ++scanRevision.current : scanRevision.current;
    setScanning(true);
    setError("");
    if (reset) {
      setKeys([]);
      setNextCursor(null);
      setSelected(null);
      setCreating(false);
      setResult(null);
    }
    try {
      const page = await databaseData(commands.listRedisKeys({ connectionId, database, pattern, cursor, pageSize: 50 }));
      if (revision !== scanRevision.current) return;
      setKeys((current) => {
        const merged = new Map((reset ? [] : current).map((key) => [key.keyBase64, key]));
        for (const key of page.keys) merged.set(key.keyBase64, key);
        return [...merged.values()].slice(0, 2000);
      });
      setNextCursor(page.nextCursor);
      onStatus(`Redis DB ${database} · ${Math.min(2000, (reset ? 0 : keys.length) + page.keys.length)} keys`, `SCAN ${pattern}`);
    } catch (cause) {
      if (revision === scanRevision.current) {
        const message = databaseError(cause);
        setError(message);
      }
    } finally {
      if (revision === scanRevision.current) setScanning(false);
    }
  }, [connectionId, database, keys.length, onStatus, pattern]);

  const awaitingScan = useRef(false);
  const scanOnOpen = useEffectEvent(() => {
    if (!awaitingScan.current) return;
    awaitingScan.current = false;
    void scan(null, true);
  });
  useEffect(() => {
    scanRevision.current += 1;
    setKeys([]);
    setSelected(null);
    setNextCursor(null);
    setResult(null);
    awaitingScan.current = true;
    return () => { scanRevision.current += 1; };
  }, [connectionId, database]);
  useEffect(() => {
    if (!visible || !awaitingScan.current) return;
    const timer = setTimeout(() => scanOnOpen(), 0);
    return () => clearTimeout(timer);
  }, [connectionId, database, visible]);

  useEffect(() => {
    if (selected) {
      setAction(defaultAction[selected.keyType]);
      setForm((current) => selected.keyType === "stream" ? { ...current, start: "-", end: "+", streamId: "*" } : { ...current, start: "0", end: "49" });
    }
    else if (creating) setAction("set");
    setResult(null);
    setError("");
  }, [selected?.keyBase64, creating]);

  function update<K extends keyof CommandForm>(key: K, value: CommandForm[K]) {
    setForm((current) => ({ ...current, [key]: value }));
  }

  function valueBytes(value: string): string {
    return base64Input ? value : encodeBase64(value);
  }

  function buildCommand(cursorOverride?: string): RedisCommand {
    const keyBase64 = selected?.keyBase64 ?? (creating ? valueBytes(form.key) : "");
    if (!keyBase64) throw new Error("请先选择 Redis 键，或新建 String 键");
    const valueBase64 = valueBytes(form.value);
    const fieldBase64 = valueBytes(form.field);
    const cursor = cursorOverride ?? form.cursor;
    switch (action) {
      case "get": return { kind: "get", keyBase64 };
      case "set": return { kind: "set", keyBase64, valueBase64 };
      case "hScan": return { kind: "hScan", keyBase64, cursor, count: parseInteger(form.count, "读取数量") };
      case "hSet": return { kind: "hSet", keyBase64, fieldBase64, valueBase64 };
      case "hDel": return { kind: "hDel", keyBase64, fieldBase64 };
      case "lRange": return { kind: "lRange", keyBase64, start: parseInteger(form.start, "起始位置"), end: parseInteger(form.end, "结束位置") };
      case "lSet": return { kind: "lSet", keyBase64, index: parseInteger(form.index, "List 索引"), valueBase64 };
      case "lPush": return { kind: "lPush", keyBase64, valueBase64 };
      case "rPush": return { kind: "rPush", keyBase64, valueBase64 };
      case "lRem": return { kind: "lRem", keyBase64, count: parseInteger(form.count, "删除数量"), valueBase64 };
      case "sScan": return { kind: "sScan", keyBase64, cursor, count: parseInteger(form.count, "读取数量") };
      case "sAdd": return { kind: "sAdd", keyBase64, memberBase64: valueBase64 };
      case "sRem": return { kind: "sRem", keyBase64, memberBase64: valueBase64 };
      case "zScan": return { kind: "zScan", keyBase64, cursor, count: parseInteger(form.count, "读取数量") };
      case "zAdd": {
        const score = Number(form.score);
        if (!Number.isFinite(score)) throw new Error("ZSet 分数必须是有限数字");
        return { kind: "zAdd", keyBase64, memberBase64: valueBase64, score };
      }
      case "zRem": return { kind: "zRem", keyBase64, memberBase64: valueBase64 };
      case "xRange": return { kind: "xRange", keyBase64, start: form.start || "-", end: form.end || "+", count: parseInteger(form.count, "读取数量") };
      case "xAdd": return { kind: "xAdd", keyBase64, id: form.streamId || "*", fields: [{ fieldBase64, valueBase64 }] };
      case "xDel": return { kind: "xDel", keyBase64, id: form.streamId };
      case "pttl": return { kind: "pttl", keyBase64 };
      case "expire": return { kind: "expire", keyBase64, milliseconds: parseInteger(form.milliseconds, "过期时间") };
      case "persist": return { kind: "persist", keyBase64 };
    }
  }

  async function execute(command: RedisCommand) {
    setExecuting(true);
    setError("");
    try {
      const response = await databaseData(commands.executeRedisCommand({ connectionId, database, command }));
      setResult(response);
      if (["hScan", "sScan", "zScan", "xRange"].includes(command.kind)) {
        setForm((current) => ({ ...current, cursor: response.nextCursor ?? "0" }));
      }
      onStatus(`Redis DB ${database} · ${selected?.displayName ?? form.key}`, response.message);
      if (["set", "hSet", "lSet", "lPush", "rPush", "sAdd", "zAdd", "xAdd", "expire", "persist"].includes(command.kind)) {
        toast.success(response.message);
      }
    } catch (cause) {
      const message = databaseError(cause);
      setError(message);
    } finally {
      setExecuting(false);
    }
  }

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    try {
      const command = buildCommand();
      if (isDeletion(command.kind)) setPendingCommand(command);
      else void execute(command);
    } catch (cause) {
      const message = databaseError(cause);
      setError(message);
    }
  }

  const commandKey = selected?.displayName ?? form.key;
  const actionOptions = creating ? ["set" as const] : selected ? actionsByType[selected.keyType] : [];
  const hasMoreKeys = nextCursor !== null && keys.length < 2000;

  return <section className="redis-workbench" aria-label="Redis 键浏览与命令">
    <header className="redis-workbench__toolbar">
      <label className="field-label">逻辑库<Select value={String(database)} onValueChange={(value) => setDatabase(Number(value))}><SelectTrigger aria-label="Redis 逻辑库"><SelectValue /></SelectTrigger><SelectContent>{databases.map((name) => <SelectItem key={name} value={name}>{`DB ${name}`}</SelectItem>)}</SelectContent></Select></label>
    </header>
    <div className="redis-workbench__columns">
      <section className="redis-workbench__keys" aria-label="Redis 键列表">
        <div className="redis-workbench__search">
          <label className="field-label" htmlFor="redis-key-pattern">键模式</label>
          <div><input id="redis-key-pattern" value={pattern} maxLength={256} onChange={(event) => setPattern(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); if (!scanning) void scan(null, true); } }} /><button className="button button--primary" disabled={scanning || !pattern} aria-label="扫描键" onClick={() => { void scan(null, true); }}>{scanning ? <LoaderCircle className="is-spinning" size={14} /> : <Search size={14} />}扫描</button></div>
          <div className="redis-workbench__key-actions"><span>{keys.length} 个键{keys.length >= 2000 ? " · 已达本地显示上限" : ""}</span><button className="icon-button" disabled={scanning} aria-label="刷新键列表" onClick={() => { void scan(null, true); }}><RefreshCw size={14} /></button><button className="button button--secondary" onClick={() => { setSelected(null); setCreating(true); setForm(initialForm); setResult(null); }}><Plus size={14} />新建 String</button></div>
        </div>

        <div className="redis-workbench__key-list" ref={keyScroll} onScroll={event => { if (visible) scrollOffset.current = event.currentTarget.scrollTop; }} role="list" aria-label="Redis 键">
          <div style={{ height: visibleKeys.getTotalSize(), position: "relative" }}>{visibleKeys.getVirtualItems().map((item) => {
            const key = keys[item.index];
            return key ? <button key={item.key} type="button" role="listitem" data-index={item.index} ref={visibleKeys.measureElement} className="redis-workbench__key" aria-pressed={selected?.keyBase64 === key.keyBase64} style={{ position: "absolute", transform: `translateY(${item.start}px)` }} onClick={() => { setCreating(false); setSelected(key); }}><span>{key.displayName}</span><small>{key.keyType} · {key.ttlMillis < 0 ? "无过期" : `${key.ttlMillis} ms`}</small></button> : null;
          })}</div>
        </div>
        {hasMoreKeys && <button className="button button--secondary redis-workbench__more" disabled={scanning} onClick={() => { void scan(nextCursor, false); }}>{scanning ? "正在读取…" : "加载下一页"}</button>}

        {!keys.length && !scanning && !error && <p className="database-muted">{nextCursor ? "尚未扫描到匹配键，请加载下一页继续扫描。" : "当前逻辑库没有匹配的键。"}</p>}
      </section>

      <section className="redis-workbench__detail" aria-label="Redis 命令工作区">
        {creating || selected ? <>
          <div className="redis-workbench__detail-heading"><div><strong>{creating ? "新建 String" : commandKey}</strong><small>{creating ? "SET 将创建键" : `${selected?.keyType} · ${selected?.ttlMillis === -1 ? "无过期时间" : `${selected?.ttlMillis} ms`}`}</small></div><label><input type="checkbox" checked={base64Input} onChange={(event) => setBase64Input(event.target.checked)} />二进制字段和值按 Base64 输入</label></div>
          {creating && <label className="field-label">键名（UTF-8）<input required maxLength={5464} value={form.key} onChange={(event) => update("key", event.target.value)} placeholder={base64Input ? "Base64 编码的键名" : "例如 cache:user:42"} /></label>}
          <form className="redis-workbench__command" onSubmit={submit}>
            <label className="field-label">原生命令<Select value={action} onValueChange={(value) => { if (actionOptions.includes(value as RedisAction)) setAction(value as RedisAction); setResult(null); }}><SelectTrigger aria-label="Redis 原生命令"><SelectValue /></SelectTrigger><SelectContent>{actionOptions.map((item) => <SelectItem key={item} value={item}>{actionLabels[item]}</SelectItem>)}</SelectContent></Select></label>
            {actionOptions.length > 0 && <CommandFields action={action} form={form} update={update} />}
            <div className="redis-workbench__command-actions"><button className={`button ${isDeletion(action) ? "database-page__delete" : "button--primary"}`} type="submit" disabled={executing}>{executing ? "执行中…" : "执行命令"}</button>{action === "pttl" && selected && <span className="database-muted">PTTL 可返回 -1（无过期）或 -2（键不存在）。</span>}</div>
          </form>

          {result && <section className="redis-workbench__result" aria-live="polite"><div className="redis-workbench__result-heading"><strong>{result.message}</strong>{result.integer !== null && <span>结果：{result.integer}</span>}{result.ttlMillis !== null && <span>TTL：{result.ttlMillis} ms</span>}</div>
            {result.valueBase64 !== null && <pre>{decodeBase64(result.valueBase64)}</pre>}
            {result.entries.length > 0 && <ul>{result.entries.map((entry, index) => <li key={`${entry.streamId ?? ""}:${index}`}><small>{entry.streamId ?? (entry.fieldBase64 ? decodeBase64(entry.fieldBase64) : `#${index + 1}`)}{entry.score !== null ? ` · ${entry.score}` : ""}</small><span>{entry.valueBase64 === null ? "" : decodeBase64(entry.valueBase64)}</span></li>)}</ul>}
            {result.nextCursor && <button className="button button--secondary" disabled={executing} onClick={() => { void execute(buildCommand(result.nextCursor!)); }}>读取下一批（游标 {result.nextCursor}）</button>}
          </section>}
        </> : <div className="empty-panel empty-panel--fill"><p>选择一个键查看或编辑，或新建 String。</p><p>只允许 P0 定义的 Redis 命令；不提供自由命令、Lua 或阻塞操作。</p></div>}
      </section>
    </div>
    <ConfirmDialog open={pendingCommand !== null} title="确认删除 Redis 数据" description={`将对“${pendingCommand ? decodeBase64(pendingCommand.keyBase64) : commandKey}”执行 ${pendingCommand ? actionLabels[pendingCommand.kind] : "删除操作"}。该操作会立即作用于 Redis，无法撤销。`} confirmLabel="删除" confirmVariant="destructive" onOpenChange={(open) => { if (!open) setPendingCommand(null); }} onConfirm={async () => { if (!pendingCommand) return; const command = pendingCommand; setPendingCommand(null); await execute(command); }} />
  </section>;
}

function CommandFields({ action, form, update }: { action: RedisAction; form: CommandForm; update: <K extends keyof CommandForm>(key: K, value: CommandForm[K]) => void }) {
  const textValue = ["set", "hSet", "lSet", "lPush", "rPush", "lRem", "sAdd", "sRem", "zAdd", "zRem", "xAdd"].includes(action);
  const fieldValue = ["hSet", "hDel", "xAdd"].includes(action);
  const cursor = ["hScan", "sScan", "zScan"].includes(action);
  const count = cursor || action === "xRange";
  return <div className="redis-workbench__fields">
    {fieldValue && <label className="field-label">{action === "xAdd" ? "Stream 字段" : "Hash 字段"}<input required value={form.field} onChange={(event) => update("field", event.target.value)} /></label>}
    {textValue && <label className="field-label">{["sAdd", "sRem", "zAdd", "zRem"].includes(action) ? "成员" : action === "lRem" ? "匹配值" : "值"}<textarea required rows={action === "set" || action === "hSet" || action === "xAdd" ? 4 : 2} value={form.value} onChange={(event) => update("value", event.target.value)} /></label>}
    {cursor && <label className="field-label">SCAN 游标<input inputMode="numeric" value={form.cursor} onChange={(event) => update("cursor", event.target.value)} /></label>}
    {count && <label className="field-label">读取数量（1—100）<input type="number" min={1} max={100} value={form.count} onChange={(event) => update("count", event.target.value)} /></label>}
    {(action === "lRange" || action === "xRange") && <><label className="field-label">起始位置 / ID<input value={form.start} onChange={(event) => update("start", event.target.value)} /></label><label className="field-label">结束位置 / ID<input value={form.end} onChange={(event) => update("end", event.target.value)} /></label></>}
    {["lSet", "lRem"].includes(action) && <label className="field-label">{action === "lSet" ? "List 索引" : "删除数量（0 表示全部匹配）"}<input type="number" value={form[action === "lSet" ? "index" : "count"]} onChange={(event) => update(action === "lSet" ? "index" : "count", event.target.value)} /></label>}
    {action === "zAdd" && <label className="field-label">ZSet 分数<input type="number" step="any" value={form.score} onChange={(event) => update("score", event.target.value)} /></label>}
    {["xAdd", "xDel"].includes(action) && <label className="field-label">Stream ID<input value={form.streamId} onChange={(event) => update("streamId", event.target.value)} /></label>}
    {action === "expire" && <label className="field-label">过期毫秒（1—365 天）<input type="number" min={1} max={31_536_000_000} value={form.milliseconds} onChange={(event) => update("milliseconds", event.target.value)} /></label>}
  </div>;
}
