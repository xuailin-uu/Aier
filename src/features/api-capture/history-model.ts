import type { CaptureHistoryEntry, CollectionRequestHistoryEntry } from "../../lib/ipc/bindings";
export function historyDate(value: string) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "未知日期";
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}
type HistoryRow = { kind: "date"; key: string; date: string } | { kind: "debug"; key: string; value: CaptureHistoryEntry } | { kind: "api"; key: string; value: CollectionRequestHistoryEntry };
export function historyRows(items: (CaptureHistoryEntry | CollectionRequestHistoryEntry)[], collapsed: Set<string>): HistoryRow[] {
  const rows: HistoryRow[] = [];
  let previous = "";
  for (const value of items) {
    const date = historyDate("entry" in value ? value.entry.startedAt : value.startedAt);
    if (date !== previous) { rows.push({ kind: "date", key: `date-${date}`, date }); previous = date; }
    if (!collapsed.has(date)) rows.push("entry" in value ? { kind: "api", key: value.entry.id, value } : { kind: "debug", key: value.id, value });
  }
  return rows;
}

export type HistoryTab = { key: string; kind: "debug"; value: CaptureHistoryEntry } | { key: string; kind: "api"; value: CollectionRequestHistoryEntry };
export type HistoryWorkspaceState = { tabs: HistoryTab[]; selected: string };
export const historyTabLimit = 32;
export const emptyHistoryWorkspace: HistoryWorkspaceState = { tabs: [], selected: "" };
export function historyTab(value: CaptureHistoryEntry | CollectionRequestHistoryEntry): HistoryTab {
  return "entry" in value ? { kind: "api", key: `api:${value.entry.id}`, value } : { kind: "debug", key: `debug:${value.id}`, value };
}
export type HistoryWorkspaceAction = { type: "open"; tab: HistoryTab } | { type: "select"; key: string } | { type: "close"; keys: string[] } | { type: "rename"; id: string; name: string };
export function historyWorkspaceReducer(state: HistoryWorkspaceState, action: HistoryWorkspaceAction): HistoryWorkspaceState {
  if (action.type === "open") {
    if (state.tabs.some(tab => tab.key === action.tab.key)) return { ...state, selected: action.tab.key };
    if (state.tabs.length >= historyTabLimit) return state;
    return { tabs: [...state.tabs, action.tab], selected: action.tab.key };
  }
  if (action.type === "select") return state.tabs.some(tab => tab.key === action.key) ? { ...state, selected: action.key } : state;
  if (action.type === "rename") return { ...state, tabs: state.tabs.map(tab => tab.kind === "debug" && tab.value.id === action.id ? { ...tab, value: { ...tab.value, name: action.name } } : tab) };
  const tabs = state.tabs.filter(tab => !action.keys.includes(tab.key));
  if (tabs.some(tab => tab.key === state.selected)) return { tabs, selected: state.selected };
  const index = state.tabs.findIndex(tab => tab.key === state.selected);
  return { tabs, selected: tabs[Math.min(Math.max(index, 0), tabs.length - 1)]?.key ?? "" };
}
