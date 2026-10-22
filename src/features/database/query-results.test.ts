import { describe, expect, it } from "vitest";
import type { DatabaseQueryFrame, DatabaseQueryPayload, DatabaseTableDefinition } from "../../lib/ipc/bindings";
import { databaseValueText, isNullDatabaseValue, QueryResults } from "./query-results";
const frame = (sequence: number, payload: DatabaseQueryPayload, resultSetIndex = 0): DatabaseQueryFrame => ({ taskId: "task", sequence, resultSetIndex, payload });
const terminal: DatabaseQueryPayload = { type: "terminal", outcome: "completed", rows: 1, elapsedMs: 12, truncated: false, error: null, sessionClosed: false, transaction: { mode: "autoCommit", state: "idle" }, statementsCompleted: 1, implicitCommit: false, tableSave: null };

describe("database result semantics and page cache", () => {
  it("styles SQL NULL and JSON null alike without confusing text or JSON strings with null", () => {
    expect(isNullDatabaseValue({ type: "null" })).toBe(true);
    expect(isNullDatabaseValue({ type: "json", value: " null ", truncated: false })).toBe(true);
    expect(isNullDatabaseValue({ type: "json", value: '"null"', truncated: false })).toBe(false);
    expect(isNullDatabaseValue({ type: "json", value: "null", truncated: true })).toBe(false);
    expect(isNullDatabaseValue({ type: "text", value: "null", truncated: false })).toBe(false);
  });
  it("clears a failed run's busy state without letting stale cleanup disable a newer run", () => {
    const cache = new QueryResults(); cache.begin("tab", 1);
    cache.interrupt("tab", 1, "session closed"); expect(cache.entries.get("tab")?.busy).toBe(false);
    cache.begin("tab", 2); cache.interrupt("tab", 1, "late failure");
    expect(cache.entries.get("tab")?.busy).toBe(true);
    cache.interrupt("tab", 2, "cancelled"); expect(cache.entries.get("tab")?.busy).toBe(false);
  });
  it("replaces preserved table rows without accumulating their cache charge across refreshes", () => {
    const cache = new QueryResults(8192);
    const definition: DatabaseTableDefinition = { database: "fixture", schema: null, table: "items", engine: "SQLite", schemaHash: "hash", columns: [], keyColumns: [], editable: false, readOnlyReason: null, totalRows: "1" };
    let charge = 0;
    for (let generation = 1; generation <= 40; generation += 1) {
      cache.begin("table", generation, true);
      if (generation > 1) expect(cache.entries.get("table")?.sets[0]?.rows).toHaveLength(1);
      expect(cache.accept("table", generation, frame(1, { type: "tableInfo", definition }), "table")).toBe("accepted");
      expect(cache.accept("table", generation, frame(2, { type: "columns", columns: [{ name: "value", nativeType: "TEXT" }] }), "table")).toBe("accepted");
      expect(cache.accept("table", generation, frame(3, { type: "rows", rows: [[{ type: "text", value: "kept", truncated: false }]] }), "table")).toBe("accepted");
      cache.accept("table", generation, frame(4, { type: "resultEnd", rows: 1, affectedRows: "0" }), "table");
      cache.accept("table", generation, frame(5, terminal), "table");
      const next = cache.entries.get("table")?.bytes ?? 0;
      if (generation === 1) charge = next;
      expect(next).toBe(charge);
    }
  });
  it("retains big integers, exact decimals, null and binary without number conversion", () => {
    expect(databaseValueText({ type: "integer", value: "18446744073709551615" })).toBe("18446744073709551615");
    expect(databaseValueText({ type: "decimal", value: "123456789012345678901.000000000000001" })).toBe("123456789012345678901.000000000000001");
    expect(databaseValueText({ type: "null" })).toBe("NULL");
    expect(databaseValueText({ type: "text", value: "", truncated: false })).toBe("");
    expect(databaseValueText({ type: "binary", base64: "AAH/", bytes: 3, truncated: false })).toContain("AAH/");
    expect(databaseValueText({ type: "temporal", value: "0000-00-00", nativeType: "DATE", zone: null })).toBe("0000-00-00");
  });
  it("retains empty result metadata and separate ordered result sets", () => {
    const cache = new QueryResults(); cache.begin("tab", 1);
    expect(cache.accept("tab", 1, frame(1, { type: "columns", columns: [{ name: "empty", nativeType: "BIGINT" }] }), "tab")).toBe("accepted");
    cache.accept("tab", 1, frame(2, { type: "resultEnd", rows: 0, affectedRows: "0" }), "tab");
    cache.accept("tab", 1, frame(3, { type: "columns", columns: [{ name: "v", nativeType: "DECIMAL" }] }, 1), "tab");
    cache.accept("tab", 1, frame(4, { type: "rows", rows: [[{ type: "decimal", value: "1.00000001" }]] }, 1), "tab");
    cache.accept("tab", 1, frame(5, terminal, 1), "tab");
    expect(cache.entries.get("tab")?.sets[0]?.columns[0]?.name).toBe("empty");
    expect(cache.entries.get("tab")?.sets[0]?.rows).toHaveLength(0);
    expect(cache.entries.get("tab")?.sets[1]?.rows).toHaveLength(1);
    expect(cache.entries.get("tab")?.busy).toBe(false);
  });
  it("rejects missing, reordered or wrong-task frames", () => {
    const cache = new QueryResults(); cache.begin("tab", 1);
    expect(cache.accept("tab", 1, frame(2, { type: "started" }), "tab")).toBe("sequence");
    expect(cache.accept("tab", 1, frame(1, { type: "started" }), "tab")).toBe("accepted");
    expect(cache.accept("tab", 1, { ...frame(2, terminal), taskId: "foreign" }, "tab")).toBe("sequence");
  });
  it("ignores old generations and frames after terminal", () => {
    const cache = new QueryResults(); cache.begin("tab", 2);
    expect(cache.accept("tab", 1, frame(1, { type: "started" }), "tab")).toBe("stale");
    expect(cache.accept("tab", 2, frame(1, terminal), "tab")).toBe("accepted");
    expect(cache.accept("tab", 2, frame(2, { type: "started" }), "tab")).toBe("stale");
  });
  it("refuses a frame before retaining data beyond the cache budget", () => {
    const cache = new QueryResults(1024); cache.begin("tab", 1);
    cache.accept("tab", 1, frame(1, { type: "columns", columns: [{name:"value",nativeType:"TEXT"}] }), "tab");
    const before = cache.entries.get("tab")?.bytes;
    expect(cache.accept("tab", 1, frame(2, { type: "rows", rows: [[{ type: "text", value: "x".repeat(2048), truncated: false }]] }), "tab")).toBe("limit");
    expect(cache.entries.get("tab")?.bytes).toBe(before);
    expect(cache.entries.get("tab")?.sets[0]?.rows).toHaveLength(0);
  });
  it("releases inactive completed results before retaining a new result", () => {
    const cache = new QueryResults(8192);
    const fill = (id: string) => {
      cache.begin(id, 1);
      cache.accept(id, 1, frame(1, { type: "columns", columns: [{ name: "v", nativeType: "TEXT" }] }), id);
      return cache.accept(id, 1, frame(2, { type: "rows", rows: [[{ type: "text", value: "x".repeat(2000), truncated: false }]] }), id);
    };
    expect(fill("old")).toBe("accepted"); cache.accept("old", 1, frame(3, terminal), "old");
    expect(fill("new")).toBe("accepted");
    expect(cache.entries.get("old")?.sets).toHaveLength(0);
    expect(cache.entries.get("old")?.message).toContain("旧结果已释放");
    expect(cache.entries.get("new")?.sets[0]?.rows).toHaveLength(1);
  });
  it("does not evict running or active results to hide overflow", () => {
    const cache = new QueryResults(8192);
    for (const id of ["active", "new"]) {
      cache.begin(id, 1); cache.accept(id, 1, frame(1, { type: "columns", columns: [{ name: "v", nativeType: "TEXT" }] }), "active");
    }
    expect(cache.accept("active", 1, frame(2, { type: "rows", rows: [[{ type: "text", value: "x".repeat(2000), truncated: false }]] }), "active")).toBe("accepted");
    expect(cache.accept("new", 1, frame(2, { type: "rows", rows: [[{ type: "text", value: "x".repeat(2000), truncated: false }]] }), "active")).toBe("limit");
    expect(cache.entries.get("active")?.sets[0]?.rows).toHaveLength(1);
  });
  it("marks typed truncation and clears data when tabs or page close", () => {
    expect(databaseValueText({ type: "json", value: '{"partial":', truncated: true })).toContain("值已截断");
    const cache = new QueryResults(); cache.begin("one", 1); cache.begin("two", 1);
    cache.remove("one"); expect(cache.entries.has("one")).toBe(false);
    cache.clear(); expect(cache.entries.size).toBe(0);
  });
  it("preserves affected row counts above JS safe integer and reports partial commit risk", () => {
    const cache = new QueryResults(); cache.begin("tab", 1);
    cache.accept("tab", 1, frame(1, {type:"columns",columns:[]}), "tab");
    cache.accept("tab", 1, frame(2, {type:"resultEnd",rows:0,affectedRows:"18446744073709551615"}), "tab");
    expect(cache.entries.get("tab")?.sets[0]?.affectedRows).toBe("18446744073709551615");
    cache.accept("tab", 1, frame(3, {...terminal, type:"terminal", outcome:"failed", error:{code:"database.conflict",message:"约束失败",requestId:"request",retryable:false,field:null}, statementsCompleted:1, implicitCommit:true}), "tab");
    expect(cache.entries.get("tab")?.message).toContain("已完成 1 条");
    expect(cache.entries.get("tab")?.message).toContain("已提交操作不会撤销");
    expect(cache.entries.get("tab")?.message).toContain("DDL 可能已隐式提交");
  });

  it("always accepts a bounded terminal even when row retention is full", () => {
    const cache = new QueryResults(4096); cache.begin("tab", 1);
    cache.accept("tab", 1, frame(1, {type:"columns",columns:[{name:"v",nativeType:"TEXT"}]}), "tab");
    expect(cache.accept("tab", 1, frame(2, {type:"rows",rows:[[{type:"text",value:"x".repeat(1200),truncated:false}]]}), "tab")).toBe("accepted");
    const final = frame(3, {...terminal, tableSave:{inserted:1,updated:0,deleted:0,committed:true}});
    expect((cache.entries.get("tab")?.bytes ?? 0) + JSON.stringify(final).length * 2 + 256).toBeGreaterThan(4096);
    expect(cache.accept("tab", 1, final, "tab")).toBe("accepted");
    expect(cache.entries.get("tab")?.summary?.tableSave?.committed).toBe(true);
    expect(cache.entries.get("tab")?.busy).toBe(false);
  });
  it("keeps a protected dirty tab and refuses new row data instead of evicting it", () => {
    const cache = new QueryResults(8192, (id) => id === "dirty");
    cache.begin("dirty", 1); cache.accept("dirty", 1, frame(1, {type:"columns",columns:[{name:"v",nativeType:"TEXT"}]}), "dirty");
    cache.accept("dirty", 1, frame(2, {type:"rows",rows:[[{type:"text",value:"x".repeat(2000),truncated:false}]]}), "dirty"); cache.accept("dirty", 1, frame(3, terminal), "dirty");
    cache.begin("new", 1); cache.accept("new", 1, frame(1, {type:"columns",columns:[{name:"v",nativeType:"TEXT"}]}), "new");
    expect(cache.accept("new", 1, frame(2, {type:"rows",rows:[[{type:"text",value:"x".repeat(2000),truncated:false}]]}), "new")).toBe("limit");
    expect(cache.entries.get("dirty")?.sets[0]?.rows).toHaveLength(1);
    cache.begin("dirty", 2, true); expect(cache.entries.get("dirty")?.sets[0]?.rows).toHaveLength(1);
  });
  it("joins full value chunks only on success and releases preview retention on close", () => {
    const cache = new QueryResults(); cache.begin("tab", 1);
    cache.accept("tab", 1, frame(1, {type:"cellPreview",column:"text",originalHash:"a".repeat(64),totalBytes:"6",truncated:false,isNull:false}), "tab");
    cache.accept("tab", 1, frame(2, {type:"cellPreviewChunk",text:"中文"}), "tab");
    expect(cache.entries.get("tab")?.preview?.value).toBeNull();
    cache.accept("tab", 1, frame(3, terminal), "tab");
    expect(cache.entries.get("tab")?.preview?.value).toBe("中文");
    cache.clearPreview("tab"); expect(cache.entries.get("tab")?.preview).toBeNull();
    expect(cache.entries.get("tab")?.bytes).toBe(0);
  });

});
