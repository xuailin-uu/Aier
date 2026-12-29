import { describe, expect, it } from "vitest";
import type { CaptureHistoryEntry, CollectionRequestHistoryEntry } from "../../lib/ipc/bindings";
import { historyPositionTab, restoreHistory, emptyHistoryWorkspace, historyDate, historyRows, historyTab, historyWorkspaceReducer } from "./history-model";
const today = new Date(2026, 2, 4, 12).toISOString();
const old = new Date(2026, 1, 15, 12).toISOString();
const debug = (id: string, startedAt = today): CaptureHistoryEntry => ({ id, startedAt, name: id, count: 3 });
const api = (id: string, startedAt = today): CollectionRequestHistoryEntry => ({ collectionId: "collection", url: `https://example.test/${id}`, entry: { id, nodeId: null, name: id, method: "POST", target: "https://example.test", state: "completed", status: 200, startedAt, durationMs: 1, receivedBytes: 2 } });
describe("API history date groups", () => {
  it("groups requests by local date without dropping method or full URL", () => {
    const values = [api("a"), api("b"), api("c", old)];
    const rows = historyRows(values, new Set());
    expect(rows.map(row => row.kind)).toEqual(["date", "api", "api", "date", "api"]);
    expect(rows[0]).toEqual({ kind: "date", key: "date-2026-03-04", date: "2026-03-04" });
    expect(rows[2]).toMatchObject({ key: "b", value: { url: "https://example.test/b", entry: { method: "POST" } } });
  });
  it("collapses one date while preserving older records and restores it", () => {
    const values = [debug("a"), debug("b"), debug("c", old)];
    expect(historyRows(values, new Set(["2026-03-04"])).map(row => row.key)).toEqual(["date-2026-03-04", "date-2026-02-15", "c"]);
    expect(historyRows(values, new Set()).filter(row => row.kind === "debug")).toHaveLength(3);
  });
  it("handles empty history and invalid dates", () => {
    expect(historyRows([], new Set())).toEqual([]);
    expect(historyDate("invalid")).toBe("未知日期");
    expect(historyRows([debug("a", "invalid"), debug("b", "invalid")], new Set())).toHaveLength(3);
  });
});

describe("history workspace tabs", () => {
  it("keeps debug and API histories with the same ID in separate tabs", () => {
    const first = historyWorkspaceReducer(emptyHistoryWorkspace, { type: "open", tab: historyTab(debug("same")) });
    const both = historyWorkspaceReducer(first, { type: "open", tab: historyTab(api("same")) });
    expect(both.tabs.map(tab => tab.key)).toEqual(["debug:same", "api:same"]);
    expect(historyWorkspaceReducer(both, { type: "select", key: "debug:same" }).selected).toBe("debug:same");
  });
  it("reopens an existing history without duplicating or losing other tabs", () => {
    let state = historyWorkspaceReducer(emptyHistoryWorkspace, { type: "open", tab: historyTab(debug("a")) });
    state = historyWorkspaceReducer(state, { type: "open", tab: historyTab(api("b")) });
    state = historyWorkspaceReducer(state, { type: "open", tab: historyTab(debug("a")) });
    expect(state.tabs).toHaveLength(2); expect(state.selected).toBe("debug:a");
    expect(historyWorkspaceReducer(state, { type: "select", key: "missing" })).toBe(state);
  });
  it("closes the active tab to its neighbor and handles batch deletion across kinds", () => {
    let state = emptyHistoryWorkspace;
    for (const value of [debug("a"), api("b"), debug("c")]) state = historyWorkspaceReducer(state, { type: "open", tab: historyTab(value) });
    state = historyWorkspaceReducer(state, { type: "select", key: "api:b" });
    state = historyWorkspaceReducer(state, { type: "close", keys: ["api:b"] });
    expect(state.selected).toBe("debug:c");
    state = historyWorkspaceReducer(state, { type: "close", keys: ["debug:a", "debug:c"] });
    expect(state).toEqual(emptyHistoryWorkspace);
  });
  it("renames only the matching debug tab and preserves the active API tab", () => {
    let state = historyWorkspaceReducer(emptyHistoryWorkspace, { type: "open", tab: historyTab(debug("a")) });
    state = historyWorkspaceReducer(state, { type: "open", tab: historyTab(api("a")) });
    state = historyWorkspaceReducer(state, { type: "rename", id: "a", name: "新名称" });
    expect(state.tabs[0]).toMatchObject({ kind: "debug", value: { name: "新名称" } });
    expect(state.tabs[1]).toMatchObject({ kind: "api", value: { entry: { name: "a" } } });
    expect(state.selected).toBe("api:a");
  });
  it("restores more than 32 history tabs and reselects an existing tab without duplication", () => {
    let state = emptyHistoryWorkspace;
    for (let index = 0; index < 64; index++) state = historyWorkspaceReducer(state, { type: "open", tab: historyTab(debug(String(index))) });
    state = historyWorkspaceReducer(state, { type: "open", tab: historyTab(api("last")) });
    expect(state.selected).toBe("api:last");
    const restored = restoreHistory({ tabs: state.tabs.map(historyPositionTab), selected: state.selected, collapsed: [], offset: 0, record: null });
    expect(restored.tabs.map(tab => tab.key)).toEqual(state.tabs.map(tab => tab.key));
    const selected = historyWorkspaceReducer(restored, { type: "open", tab: historyTab(debug("0")) });
    expect(selected.tabs).toHaveLength(65);
    expect(selected.selected).toBe("debug:0");
  });
});

it("rehydrates open history tabs by identity without carrying the target or request body", () => {
  const request = api("one");
  request.url = "http://127.0.0.1/?only-in-original";
  const tabs = [historyTab(debug("one")), historyTab(request)].map(historyPositionTab);
  const position = { tabs, selected: "api:one", collapsed: [], offset: 100, record: null };
  const restored = restoreHistory(position);
  expect(JSON.stringify(position)).not.toContain("only-in-original");
  expect(restored.tabs.map(tab => tab.key)).toEqual(["debug:one", "api:one"]);
  expect(restored.selected).toBe("api:one");
  expect(restored.tabs.map(historyPositionTab)).toEqual(tabs);
});
