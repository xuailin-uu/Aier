import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useWorkspaceTabsStore } from "../stores/workspace-tabs-store";
import { workspaceEmptyPath } from "./workspace-navigation";
import { createResumeTransaction } from "./workspace-resume";
import {
  acquireWorkspaceLease, getWorkspaceResourceCounts, prepareResume, subscribeWorkspaceResources,
} from "./workspace-resources";

const legacy = "toolbox:workspace-resume-v1";
const key = "toolbox:workspace-resume-v2";
const first = "47b6b60d-5983-43ca-88f1-0b01a491cfa2";
const next = "47b6b60d-5983-43ca-88f1-0b01a491cfa3";
const storage = new Map<string, string>();
const tabs = useWorkspaceTabsStore.getState();
beforeEach(() => {
  vi.stubGlobal("localStorage", {
    setItem: (k: string, v: string) => storage.set(k, v),
    getItem: (k: string) => storage.get(k) ?? null,
    removeItem: (k: string) => storage.delete(k),
  });
});
afterEach(() => {
  storage.clear();
  vi.unstubAllGlobals();
  tabs.closeAllTabs();
});

it("waits for both real routes and host confirmation before consuming a restored split", () => {
  tabs.openTab("/system/environment");
  tabs.openTab("/ai/prompt");
  tabs.openTab("/system/environment");
  tabs.splitTab("/ai/prompt", "right");
  tabs.setSplitRatio(44);
  tabs.focusPane("split");
  expect(prepareResume("/system/environment", first)).toBe(true);
  expect(storage.has(legacy)).toBe(false);
  tabs.closeAllTabs();
  const committed = new Set<string>();
  const resume = createResumeTransaction((path, pane) => committed.has(pane + path));
  expect(resume.restore(next)).toBe("/overview");
  expect(useWorkspaceTabsStore.getState().tabPaths).toEqual([]);
  expect(resume.restore(first)).toBe("/system/environment");
  expect(resume.generation()).toBe(first);
  expect(useWorkspaceTabsStore.getState()).toMatchObject({
    lastWorkPath: "/system/environment", tabPaths: ["/system/ports", "/ai/prompt"],
    systemPath: "/system/environment", focusedPane: "split",
    split: { path: "/ai/prompt", direction: "right", ratio: 44 },
  });
  committed.add("primary/system/environment");
  expect(resume.confirm()).toBe(false);
  expect(storage.has(key)).toBe(true);
  committed.add("split/ai/prompt");
  expect(resume.ready()).toBe(true);
  expect(resume.confirm()).toBe(true);
  expect(resume.confirm()).toBe(true);
  expect(storage.has(key)).toBe(false);
  expect(resume.restore(first)).toBe("/overview");
});

it("preserves an explicitly empty workspace, including the legacy format", () => {
  const resume = createResumeTransaction(path => path === workspaceEmptyPath);
  expect(prepareResume(workspaceEmptyPath, first)).toBe(true);
  expect(resume.restore(first)).toBe(workspaceEmptyPath);
  expect(resume.confirm()).toBe(true);
  storage.set(legacy, JSON.stringify({ path: workspaceEmptyPath, tabPaths: [], split: null }));
  expect(resume.restore()).toBe(workspaceEmptyPath);
  expect(storage.has(legacy)).toBe(true);
  expect(resume.confirm()).toBe(true);
  expect(storage.size).toBe(0);
});

it("restores legacy subpages and ignores oversized whitespace without a separate read threshold", () => {
  const resume = createResumeTransaction(() => true);
  storage.set(legacy, " ".repeat(2050) + JSON.stringify({
    path: "/system/network", tabPaths: ["/system/ports"], split: null,
  }));
  expect(resume.restore()).toBe("/system/network");
  expect(useWorkspaceTabsStore.getState().systemPath).toBe("/system/network");
  expect(resume.confirm()).toBe(true);
});

it("rejects unregistered settings, corrupted state and foreign paths before changing any tab", () => {
  expect(prepareResume("/settings/ai/general")).toBe(false);
  expect(prepareResume("/settings/unknown")).toBe(false);
  expect(storage.size).toBe(0);
  const resume = createResumeTransaction(() => true);
  for (const raw of ["{", "x".repeat(2049), JSON.stringify({ tabPaths: ["/ai/chat", "https://example.invalid"] })]) {
    storage.set(legacy, raw);
    expect(resume.restore()).toBe("/overview");
    expect(useWorkspaceTabsStore.getState().tabPaths).toEqual([]);
    expect(storage.size).toBe(0);
  }
});

it("rejects duplicates, unknown fields, inconsistent primary, split, focus and version", () => {
  tabs.openTab("/api");
  tabs.openTab("/database");
  tabs.splitTab("/api", "down");
  expect(prepareResume("/database", first)).toBe(true);
  const saved = JSON.parse(storage.get(key)!);
  tabs.closeAllTabs();
  const resume = createResumeTransaction(() => true);
  for (const invalid of [
    { version: 3 }, { path: "/settings/unknown" }, { path: "/database?q=1" },
    { tabPaths: ["/database", "/database"] }, { token: "sensitive" }, { lastWorkPath: "/overview" },
    { split: null, focusedPane: "split" }, { focusedPane: "other" },
    { split: { ...saved.split, ratio: 24.99 } }, { split: { ...saved.split, ratio: 76 } },
    { split: { ...saved.split, path: "/database" } }, { split: { ...saved.split, direction: "left" } },
    { split: { ...saved.split, path: "/ai/chat" } }, { split: { ...saved.split, url: "https://invalid" } },
  ]) {
    storage.set(key, JSON.stringify({ ...saved, ...invalid }));
    expect(resume.restore(first)).toBe("/overview");
    expect(useWorkspaceTabsStore.getState().tabPaths).toEqual([]);
  }
  expect(prepareResume("/overview", "not a generation")).toBe(false);
});

it("does not consume a subsequent generation on late cancellation or confirmation", () => {
  tabs.openTab("/api");
  const old = createResumeTransaction(() => true);
  const newer = createResumeTransaction(() => true);
  expect(old.prepare("/api", first)).toBe(true);
  expect(old.restore(first)).toBe("/api");
  expect(newer.prepare("/api", next)).toBe(true);
  old.cancel();
  expect(old.confirm()).toBe(false);
  expect(newer.restore(next)).toBe("/api");
  expect(newer.confirm()).toBe(true);
  expect(storage.size).toBe(0);
});

it("denies hibernation on unavailable storage, failed writes and unreadable round trips", () => {
  tabs.openTab("/files/explorer");
  vi.stubGlobal("localStorage", null);
  expect(prepareResume("/files/explorer")).toBe(false);
  vi.stubGlobal("localStorage", { setItem() { throw new Error("quota"); } });
  expect(prepareResume("/files/explorer")).toBe(false);
  vi.stubGlobal("localStorage", { setItem() {}, getItem() { return "{}"; } });
  expect(prepareResume("/files/explorer")).toBe(false);
});

it("counts owners instead of paths, tolerates late cleanup and notifies on final release", async () => {
  tabs.openTab("/api");
  const observed: ReturnType<typeof getWorkspaceResourceCounts>[] = [];
  const stop = subscribeWorkspaceResources(() => observed.push(getWorkspaceResourceCounts()));
  const releaseFirst = acquireWorkspaceLease("/api", "consumer");
  const releaseSecond = acquireWorkspaceLease("/api", "consumer");
  const releaseDraft = acquireWorkspaceLease("/api", "dirty");
  const releaseCommand = acquireWorkspaceLease("/api", "pending");
  await Promise.resolve();
  expect(observed).toEqual([{
    activeViews: 0, retainedViews: 0, emptyContainers: 0, consumers: 2, dirty: 1, pending: 1, settingsBlocked: 0,
  }]);
  releaseFirst();
  releaseFirst();
  releaseDraft();
  releaseCommand();
  await Promise.resolve();
  expect(observed.at(-1)).toMatchObject({ consumers: 1, dirty: 0, pending: 0 });
  expect(prepareResume("/api", first)).toBe(false);
  releaseSecond();
  await Promise.resolve();
  expect(observed.at(-1)).toMatchObject({ consumers: 0 });
  expect(prepareResume("/api", first)).toBe(true);
  stop();
  tabs.closeAllTabs();
  await Promise.resolve();
  expect(observed).toHaveLength(3);
});

it("restores a locked developer page as About and completes the handoff without diagnostic state", () => {
  const path = "/settings/developer";
  const positions = new Map([[path, new Map<string, unknown>([["expandedIds", [12]]])]]);
  const resume = createResumeTransaction((route, pane) => route === "/settings/about" && pane === "settings", positions);
  expect(resume.prepare(path, first)).toBe(true);
  positions.clear();
  expect(resume.restore(first)).toBe("/settings/about");
  expect(positions.size).toBe(0);
  expect(resume.confirm()).toBe(true);
  expect(storage.has(key)).toBe(false);
});

it("keeps only validated diagnostic IDs and rejects out-of-range or duplicate IDs", () => {
  const path = "/settings/developer";
  storage.set("developer-toolbox.developer-entry.v1", "unlocked");
  const values = new Map<string, unknown>([
    ["before", 18], ["expandedIds", [1, 18]], ["secret", "token"], ["text", "log-body"],
  ]);
  const positions = new Map([[path, values]]);
  const resume = createResumeTransaction(() => true, positions);
  expect(resume.prepare(path, first)).toBe(true);
  const saved = JSON.parse(storage.get(key)!);
  expect(saved.position).toEqual({ before: 18, expandedIds: [1, 18] });
  positions.clear();
  expect(resume.restore(first)).toBe(path);
  expect(positions.get(path)?.get("before")).toBe(18);
  expect(positions.get(path)?.get("expandedIds")).toEqual([1, 18]);
  expect(resume.confirm()).toBe(true);
  for (const position of [
    { before: 0 }, { before: 0x1_0000_0000 }, { expandedIds: [4, 4] },
    { expandedIds: [1.5] }, { expandedIds: [null] }, { message: "sensitive" },
  ]) {
    storage.set(key, JSON.stringify({ ...saved, position }));
    expect(resume.restore(first)).toBe("/overview");
  }
});

const common = { scrollTop: 23.5, navCategory: "AI" };
const query = {
  range: { custom: { start: "2024-02-29", end: "2026-12-26" } },
  search: null, model: null, projectGroupId: first, outcome: "failed", statusClass: "4xx",
  page: 3, pageSize: 20, sortBy: "totalDurationMs", sortDir: "asc",
};
const filters = {
  categories: ["multimodal", "image"], formats: ["responses"], capabilities: ["supportsVision"],
  includeUnset: false, range: [0, Number.MAX_SAFE_INTEGER],
};
const market = {
  category: "developer", serviceType: "hybrid", sort: "stars", page: 5, pageSize: 40,
  identifier: "@example/service-1", fromSkills: true, paused: false, marketScrollTop: 104.25,
};

it.each([
  { path: "/settings/appearance", entry: {} },
  { path: "/settings/sync", entry: {} },
  { path: "/settings/developer", entry: { before: null, expandedIds: [1, 2] } },
  { path: "/settings/notifications", entry: {} },
  { path: "/settings/about", entry: {} },
  { path: "/settings/ai/general", entry: { memoryScope: "project", memoryExpanded: true, memoryPage: 0 } },
  { path: "/settings/ai/agent", entry: {} },
  { path: "/settings/ai/usage", entry: {
    metric: "calls", selection: { id: next, isLegacy: false }, modelKey: "e".repeat(64), logQuery: query,
  } },
  { path: "/settings/ai/providers", entry: { apiFormat: "responses", auth: "oauth", page: 5 } },
  { path: "/settings/ai/models", entry: { providers: [first], excluded: [next], unavailableOnly: false, filters, page: 3 } },
  { path: "/settings/ai/plugins", entry: { group: next, filter: "failed", skills: true, skillsPage: 2, page: 1 } },
  { path: "/settings/ai/mcp-market", entry: market },
  { path: "/settings/ai/web-search", entry: {} },
  { path: "/settings/ai/translation", entry: {} },
  { path: "/settings/ai/vector-databases", entry: {} },
  { path: "/settings/ai/parser-engines", entry: {} },
])("round-trips only approved fields for $path with the original split and focused pane", ({ path, entry }) => {
  tabs.openTab("/api");
  tabs.openTab("/system/environment");
  tabs.splitTab("/api", "down");
  tabs.focusPane("split");
  tabs.setSplitRatio(68);
  if (path === "/settings/developer") storage.set("developer-toolbox.developer-entry.v1", "unlocked");
  const initialStorage = new Map(storage);
  const position = { ...common, ...entry };
  const values = new Map<string, unknown>(Object.entries(position));
  for (const field of ["apiKey", "body", "password", "search", "commandLine", "authorization", "confirmationToken"]) {
    values.set(field, "sensitive");
  }
  const positions = new Map([[path, values]]);
  const resume = createResumeTransaction((route, pane) => route === path && pane === "settings", positions);
  expect(resume.prepare(path, first)).toBe(true);
  const raw = storage.get(key)!;
  expect(raw).not.toContain("sensitive");
  expect(JSON.parse(raw).position).toEqual(position);
  tabs.closeAllTabs();
  positions.clear();
  expect(resume.restore(first)).toBe(path);
  expect(Object.fromEntries(positions.get(path)!)).toEqual(position);
  expect(useWorkspaceTabsStore.getState()).toMatchObject({
    lastWorkPath: "/system/environment", focusedPane: "split",
    split: { direction: "down", path: "/api", ratio: 68 },
  });
  expect(resume.confirm()).toBe(true);
  expect(storage).toEqual(initialStorage);
});

it("rejects invalid metadata on both write and read, including nested fields, ranges and cross-page shape", () => {
  tabs.openTab("/api");
  const positions = new Map<string, Map<string, unknown>>();
  const resume = createResumeTransaction(() => true, positions);
  const invalid: [string, Record<string, unknown>][] = [
    ["appearance", { scrollTop: -1 }],
    ["appearance", { navCategory: "/settings/unknown" }],
    ["ai/usage", { selection: { id: first, isLegacy: "false" } }],
    ["ai/usage", { selection: { id: first, isLegacy: true, body: "forbidden" } }],
    ["ai/usage", { selection: { id: "../private", isLegacy: false } }],
    ["ai/usage", { modelKey: "plain text" }],
    ["ai/usage", { logQuery: { ...query, search: "sensitive" } }],
    ["ai/usage", { logQuery: { ...query, model: "sensitive" } }],
    ["ai/usage", { logQuery: { ...query, projectGroupId: "/tmp" } }],
    ["ai/usage", { logQuery: { ...query, outcome: "invalid" } }],
    ["ai/usage", { logQuery: { ...query, page: 0 } }],
    ["ai/usage", { logQuery: { ...query, page: 0x1_0000_0000 } }],
    ["ai/usage", { logQuery: { ...query, range: { custom: { start: "2025-02-29", end: "2025-03-01" } } } }],
    ["ai/usage", { logQuery: { ...query, range: { custom: { start: "2025-03-02", end: "2025-03-01" } } } }],
    ["ai/models", { providers: [first, first] }],
    ["ai/models", { filters: { ...filters, capabilities: ["supportsUnknown"] } }],
    ["ai/models", { filters: { ...filters, range: [100, 10] } }],
    ["ai/models", { filters: { ...filters, range: [null, 10] } }],
    ["ai/general", { memoryScope: "private text" }],
    ["ai/general", { memoryPage: 0x1_0000_0000 }],
    ["ai/plugins", { group: "not-a-project" }],
    ["ai/plugins", { skills: 1 }],
    ["ai/providers", { apiFormat: "arbitrary" }],
    ["ai/mcp-market", { identifier: "https://example.invalid/?secret" }],
    ["ai/mcp-market", { identifier: "../example" }],
    ["ai/mcp-market", { pageSize: 41 }],
    ["ai/mcp-market", { pageSize: 1.5 }],
    ["ai/mcp-market", { fromSkills: "false" }],
  ];
  for (const [route, record] of invalid) {
    const path = "/settings/" + route;
    positions.clear();
    expect(resume.prepare(path, first)).toBe(true);
    const valid = JSON.parse(storage.get(key)!);
    positions.set(path, new Map(Object.entries(record)));
    expect(resume.prepare(path, first), path).toBe(false);
    storage.set(key, JSON.stringify({ ...valid, position: record }));
    expect(resume.restore(first), path).toBe("/overview");
    expect(storage.size).toBe(0);
  }
  expect(resume.prepare("/settings/appearance", first)).toBe(true);
  const valid = JSON.parse(storage.get(key)!);
  storage.set(key, JSON.stringify({ ...valid, position: market }));
  expect(resume.restore(first)).toBe("/overview");
});
