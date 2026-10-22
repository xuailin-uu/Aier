import type { DatabaseQueryFrame, DatabaseQueryPayload, DatabaseResultColumn, DatabaseTableDefinition, DatabaseValue } from "../../lib/ipc/bindings";

export type QuerySummary = Extract<DatabaseQueryPayload, { type: "terminal" }>;
export type QueryResultSet = { columns: DatabaseResultColumn[]; rows: DatabaseValue[][]; complete: boolean; affectedRows: string };
export type CellPreview = Extract<DatabaseQueryPayload, { type: "cellPreview" }> & { chunks: string[]; value: string | null; charge: number; complete: boolean };
export type QueryResult = { generation: number; taskId: string | null; sequence: number; sets: QueryResultSet[]; table: DatabaseTableDefinition | null; preview: CellPreview | null; retainedBytes: number; summary: QuerySummary | null; bytes: number; busy: boolean; message: string };
const CACHE_LIMIT = 32 * 1024 * 1024;

// Page-owned only. Charged size includes UTF-16 JSON and conservative object /
// array overhead; received frame arrays are retained once without deep copies.
export class QueryResults {
  readonly entries = new Map<string, QueryResult>();
  constructor(private readonly limit = CACHE_LIMIT, private readonly isProtected: (id: string) => boolean = () => false) {}
  begin(id: string, generation: number, preserve = false) {
    const old = preserve ? this.entries.get(id) : undefined;
    this.entries.delete(id);
    this.entries.set(id, { generation, taskId: null, sequence: 0, sets: old?.sets ?? [], table: old?.table ?? null, preview: null, retainedBytes: old?.retainedBytes ?? 0, summary: null, bytes: old?.retainedBytes ?? 0, busy: true, message: "正在建立查询会话…" });
  }
  interrupt(id: string, generation: number, message: string) {
    const entry = this.entries.get(id);
    if (!entry || entry.generation !== generation) return;
    entry.busy = false; entry.message = message;
  }
  clearPreview(id: string) { const entry = this.entries.get(id); if (entry?.preview && !entry.busy) { entry.bytes -= entry.preview.charge; entry.preview = null; } }
  remove(id: string) { this.entries.delete(id); }
  clear() { this.entries.clear(); }
  accept(id: string, generation: number, frame: DatabaseQueryFrame, activeId: string | null): "accepted" | "stale" | "limit" | "sequence" {
    const entry = this.entries.get(id);
    if (!entry || entry.generation !== generation || !entry.busy) return "stale";
    if ((entry.taskId !== null && entry.taskId !== frame.taskId) || frame.sequence !== entry.sequence + 1 || frame.resultSetIndex > 15) return "sequence";
    const payload = frame.payload;
    // Bounded lifecycle controls use a 64 KiB reserve. Never reject a final
    // commit acknowledgement because retained result rows consumed the cache.
    if (payload.type === "terminal") {
      entry.taskId = frame.taskId; entry.sequence = frame.sequence;
      entry.summary = payload; entry.busy = false;
      if (entry.preview && payload.outcome === "completed") { entry.preview.value = entry.preview.chunks.join(""); entry.preview.chunks = []; entry.preview.complete = true; }
      entry.message = payload.error ? `${payload.error.message} · 已完成 ${payload.statementsCompleted} 条；已提交操作不会撤销${payload.implicitCommit ? " · DDL 可能已隐式提交" : ""}` : `已完成 · ${payload.rows} 行 · ${payload.elapsedMs} ms · ${payload.statementsCompleted} 条${payload.implicitCommit ? " · DDL 可能已隐式提交" : ""}`;
      return "accepted";
    }
    if (payload.type === "started") { entry.taskId = frame.taskId; entry.sequence = frame.sequence; entry.message = "正在执行…"; return "accepted"; }
    if (payload.type === "rows") {
      const result = entry.sets[frame.resultSetIndex];
      if (!result || result.rows.length + payload.rows.length > 10_000 || payload.rows.some((row) => row.length !== result.columns.length)) return "sequence";
    }
    if (payload.type === "cellPreviewChunk" && !entry.preview) return "sequence";
    if (payload.type === "tableInfo") {
      entry.bytes -= entry.retainedBytes;
      entry.retainedBytes = 0;
      entry.sets = []; entry.table = null;
    }
    const bodyLimit = Math.max(0, this.limit - Math.min(64 * 1024, Math.floor(this.limit / 16)));
    const charge = JSON.stringify(frame).length * 2 + (payload.type === "rows" ? payload.rows.reduce((size, row) => size + 64 + row.length * 128, 0) : 256);
    let total = [...this.entries.values()].reduce((size, value) => size + value.bytes, 0);
    for (const [otherId, other] of this.entries) {
      if (total + charge <= bodyLimit) break;
      if (otherId !== id && otherId !== activeId && !other.busy && !this.isProtected(otherId) && other.bytes > 0) {
        total -= other.bytes; other.bytes = 0; other.retainedBytes = 0; other.sets = []; other.table = null; other.preview = null; other.message = "旧结果已释放以满足页面缓存预算，请重新运行。";
      }
    }
    if (total + charge > bodyLimit) return "limit";
    entry.taskId = frame.taskId; entry.sequence = frame.sequence; entry.bytes += charge;
    switch (payload.type) {
      case "tableInfo": entry.table = payload.definition; entry.sets = []; entry.retainedBytes += charge; break;
      case "cellPreview": entry.preview = { ...payload, chunks: [], value: null, charge, complete: false }; break;
      case "cellPreviewChunk": if (entry.preview) { entry.preview.chunks.push(payload.text); entry.preview.charge += charge; } break;
      case "columns": entry.sets[frame.resultSetIndex] = { columns: payload.columns, rows: [], complete: false, affectedRows: "0" }; entry.retainedBytes += charge; break;
      case "rows": {
        const result = entry.sets[frame.resultSetIndex];
        if (!result || result.rows.length + payload.rows.length > 10_000 || payload.rows.some((row) => row.length !== result.columns.length)) return "sequence";
        result.rows.push(...payload.rows); entry.retainedBytes += charge; break;
      }
      case "resultEnd": {
        const result = entry.sets[frame.resultSetIndex];
        if (result) { result.complete = true; result.affectedRows = payload.affectedRows; entry.retainedBytes += charge; }
        break;
      }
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

export function isNullDatabaseValue(value: DatabaseValue | undefined): boolean {
  return value?.type === "null" || value?.type === "json" && !value.truncated && value.value.trim() === "null";
}
