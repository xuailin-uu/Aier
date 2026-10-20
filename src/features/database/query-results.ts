import type { DatabaseQueryFrame, DatabaseQueryPayload, DatabaseResultColumn, DatabaseValue } from "../../lib/ipc/bindings";

export type QuerySummary = Extract<DatabaseQueryPayload, { type: "terminal" }>;
export type QueryResultSet = { columns: DatabaseResultColumn[]; rows: DatabaseValue[][]; complete: boolean; affectedRows: string };
export type QueryResult = { generation: number; taskId: string | null; sequence: number; sets: QueryResultSet[]; summary: QuerySummary | null; bytes: number; busy: boolean; message: string };
const CACHE_LIMIT = 32 * 1024 * 1024;

// Page-owned only. Charged size includes UTF-16 JSON and conservative object /
// array overhead; received frame arrays are retained once without deep copies.
export class QueryResults {
  readonly entries = new Map<string, QueryResult>();
  constructor(private readonly limit = CACHE_LIMIT) {}
  begin(id: string, generation: number) {
    this.entries.delete(id);
    this.entries.set(id, { generation, taskId: null, sequence: 0, sets: [], summary: null, bytes: 0, busy: true, message: "正在建立查询会话…" });
  }
  remove(id: string) { this.entries.delete(id); }
  clear() { this.entries.clear(); }
  accept(id: string, generation: number, frame: DatabaseQueryFrame, activeId: string | null): "accepted" | "stale" | "limit" | "sequence" {
    const entry = this.entries.get(id);
    if (!entry || entry.generation !== generation || !entry.busy) return "stale";
    if ((entry.taskId !== null && entry.taskId !== frame.taskId) || frame.sequence !== entry.sequence + 1 || frame.resultSetIndex > 15) return "sequence";
    const payload = frame.payload;
    const charge = JSON.stringify(frame).length * 2 + (payload.type === "rows" ? payload.rows.reduce((size, row) => size + 64 + row.length * 128, 0) : 256);
    let total = [...this.entries.values()].reduce((size, value) => size + value.bytes, 0);
    for (const [otherId, other] of this.entries) {
      if (total + charge <= this.limit) break;
      if (otherId !== id && otherId !== activeId && !other.busy && other.bytes > 0) {
        total -= other.bytes; other.bytes = 0; other.sets = []; other.message = "旧结果已释放以满足页面缓存预算，请重新运行。";
      }
    }
    if (total + charge > this.limit) return "limit";
    entry.taskId = frame.taskId; entry.sequence = frame.sequence; entry.bytes += charge;
    switch (payload.type) {
      case "started": entry.message = "正在执行…"; break;
      case "columns": entry.sets[frame.resultSetIndex] = { columns: payload.columns, rows: [], complete: false, affectedRows: "0" }; break;
      case "rows": {
        const result = entry.sets[frame.resultSetIndex];
        if (!result || result.rows.length + payload.rows.length > 10_000 || payload.rows.some((row) => row.length !== result.columns.length)) return "sequence";
        result.rows.push(...payload.rows); break;
      }
      case "resultEnd": {
        const result = entry.sets[frame.resultSetIndex];
        if (result) { result.complete = true; result.affectedRows = payload.affectedRows; }
        break;
      }
      case "terminal":
        entry.summary = payload; entry.busy = false;
        entry.message = payload.error ? `${payload.error.message} · 已完成 ${payload.statementsCompleted} 条；已提交操作不会撤销${payload.implicitCommit ? " · DDL 可能已隐式提交" : ""}` : `已完成 · ${payload.rows} 行 · ${payload.elapsedMs} ms · ${payload.statementsCompleted} 条${payload.implicitCommit ? " · DDL 可能已隐式提交" : ""}`;
        break;
    }
    return "accepted";
  }
}

export function databaseValueText(value: DatabaseValue): string {
  switch (value.type) {
    case "null": return "NULL";
    case "integer": case "decimal": case "float": return value.value;
    case "temporal": return `${value.value}${value.zone ? ` (${value.zone})` : ""}`;
    case "text": case "json": return `${value.value}${value.truncated ? "… [值已截断，只读预览]" : ""}`;
    case "binary": return `Base64: ${value.base64}${value.truncated ? "… [已截断]" : ""} (${value.bytes} 字节)`;
    case "unsupported": return `${value.nativeType}: Base64 ${value.base64}${value.truncated ? "… [已截断]" : ""}`;
  }
}
