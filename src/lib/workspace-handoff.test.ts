import { beforeEach, expect, it, vi } from "vitest";
import { createWorkspaceHandoff } from "./workspace-handoff";
import { cancelWorkspaceResume, loadWorkspaceHandoff, prepareResume, resumeWorkspace, unreadWorkspaceGeneration } from "./workspace-resources";
import { createResumeTransaction, getStoredHandoff } from "./workspace-resume";
import { useWorkspaceTabsStore } from "../stores/workspace-tabs-store";

const host = vi.hoisted(() => ({
  storeViewHandoff: vi.fn(),
  readViewHandoff: vi.fn(),
  releaseViewHandoff: vi.fn(),
}));
vi.mock("./ipc/bindings", () => ({ commands: host }));
const generation = "0473efec-7211-415f-a395-2b21748bda92";
const receipt = "0473efec-7211-415f-a395-2b21748bda93";
const next = "0473efec-7211-415f-a395-2b21748bda94";
const stored = { status: "ok", data: receipt };
const paths = ["/ai/prompt", "/ai/chat", "/system/ports", "/api", "/database"];
const location = () => new Map<string, Map<string, unknown>>([
  ["/ai/prompt", new Map<string, unknown>([["page", 2], ["query", "private"]])],
  ["/system/environment", new Map([["showPath", true]])],
  ["/ai/chat", new Map([["conversationId", next], ["draft", "private"]])],
  ["/ai/knowledge", new Map([["baseId", receipt]])],
  ["/api", new Map([["position", { page: 1 }]])],
  ["/database", new Map([["position", { page: 2 }]])],
]);
beforeEach(() => {
  vi.resetAllMocks();
  host.storeViewHandoff.mockResolvedValue(stored);
  host.releaseViewHandoff.mockResolvedValue({ status: "ok", data: true });
});

it("waits for host acknowledgement and only sends approved open pane metadata", async () => {
  const changed = vi.fn();
  const handoff = createWorkspaceHandoff(location(), changed);
  expect(handoff.prepare(paths, generation, "window")).toBeNull();
  expect(handoff.prepare(paths, generation, "window")).toBeNull();
  await vi.waitFor(() => expect(changed).toHaveBeenCalledOnce());
  expect(handoff.prepare(paths, generation, "window")).toBe(receipt);
  expect(host.storeViewHandoff).toHaveBeenCalledOnce();
  const value = host.storeViewHandoff.mock.calls[0]![3];
  expect(value).toMatchObject({
    prompt: { page: 2, view: "home" }, environment: { showPath: true },
    chat: { conversationId: next }, knowledge: null, api: { page: 1 }, database: { page: 2 },
  });
  expect(JSON.stringify(value)).not.toContain("private");
  expect(handoff.prepare([], generation, "window")).toBeUndefined();
  expect(host.releaseViewHandoff).toHaveBeenCalledWith(generation, receipt);
});

it("coalesces changes and cannot apply or release a different window acknowledgement", async () => {
  const pages = location();
  const changed = vi.fn();
  const handoff = createWorkspaceHandoff(pages, changed);
  let done!: (result: typeof stored) => void;
  const pending = new Promise<typeof stored>(resolve => { done = resolve; });
  host.storeViewHandoff.mockReturnValueOnce(pending);
  expect(handoff.prepare(paths, generation, "window")).toBeNull();
  pages.get("/ai/prompt")!.set("page", 3);
  handoff.cancel();
  host.storeViewHandoff.mockResolvedValue({ status: "ok", data: next });
  expect(handoff.prepare(paths, next, "second")).toBeNull();
  done(stored);
  await vi.waitFor(() => expect(changed).toHaveBeenCalledOnce());
  expect(handoff.prepare(paths, next, "second")).toBe(next);
  expect(host.releaseViewHandoff).toHaveBeenCalledExactlyOnceWith(generation, receipt);
});

it("holds the consumer after a failed transfer without retrying in a loop", async () => {
  const pages = location();
  const changed = vi.fn();
  const handoff = createWorkspaceHandoff(pages, changed);
  host.storeViewHandoff.mockRejectedValueOnce(new Error("offline"));
  expect(handoff.prepare(paths, generation, "window")).toBeNull();
  await vi.waitFor(() => expect(changed).toHaveBeenCalledOnce());
  expect(handoff.prepare(paths, generation, "window")).toBeNull();
  expect(host.storeViewHandoff).toHaveBeenCalledOnce();
  pages.get("/ai/prompt")!.set("page", 5);
  expect(handoff.prepare(paths, generation, "window")).toBeNull();
  await vi.waitFor(() => expect(changed).toHaveBeenCalledTimes(2));
  expect(host.storeViewHandoff.mock.calls[1]![2]).toBe(2);
  expect(handoff.prepare(paths, generation, "window")).toBe(receipt);
});

it("keeps the storage pointer after a rejected read and only consumes it after a matching commit", async () => {
  let raw: string | null = null;
  vi.stubGlobal("localStorage", {
    setItem: (_key: string, value: string) => { raw = value; },
    getItem: () => raw, removeItem: () => { raw = null; },
  });
  const tabs = useWorkspaceTabsStore.getState();
  try {
    tabs.openTab("/ai/prompt");
    const pages = new Map<string, Map<string, unknown>>();
    let ready = false;
    const layout = createResumeTransaction(() => ready);
    expect(layout.prepare("/ai/prompt", generation, receipt)).toBe(true);
    expect(getStoredHandoff(next)).toBeNull();
    expect(getStoredHandoff(generation)).toEqual({ token: receipt, paths: ["/ai/prompt"] });
    const handoff = createWorkspaceHandoff(pages, vi.fn());
    host.readViewHandoff.mockRejectedValueOnce(new Error("offline"));
    expect(await handoff.load(generation, receipt, paths)).toBe(false);
    expect(layout.restore(generation, handoff.matches)).toBe("/overview");
    expect(raw).not.toBeNull();
    host.readViewHandoff.mockResolvedValueOnce({ status: "ok", data: { prompt: { page: 2 } } });
    expect(await handoff.load(generation, receipt, paths)).toBe(true);
    expect(layout.restore(generation, handoff.matches)).toBe("/ai/prompt");
    expect(pages.get("/ai/prompt")?.get("page")).toBe(2);
    expect(layout.confirm()).toBe(false);
    expect(host.releaseViewHandoff).not.toHaveBeenCalled();
    ready = true;
    expect(layout.confirm()).toBe(true);
    handoff.confirm();
    expect(host.releaseViewHandoff).toHaveBeenCalledExactlyOnceWith(generation, receipt);
    expect(raw).toBeNull();
  } finally {
    tabs.closeAllTabs();
    vi.unstubAllGlobals();
  }
});

it("cannot overwrite an unread handoff when the user opens overview instead", async () => {
  let raw: string | null = null;
  vi.stubGlobal("localStorage", {
    setItem: (_key: string, value: string) => { raw = value; },
    getItem: () => raw, removeItem: () => { raw = null; },
  });
  const tabs = useWorkspaceTabsStore.getState();
  try {
    tabs.openTab("/ai/prompt");
    const previous = createResumeTransaction(() => false);
    expect(previous.prepare("/ai/prompt", generation, receipt)).toBe(true);
    const saved = raw;
    raw = null;
    expect(await loadWorkspaceHandoff(generation, true)).toBe(false);
    expect(unreadWorkspaceGeneration()).toBe(generation);
    expect(resumeWorkspace(generation)).toBe("/overview");
    expect(host.releaseViewHandoff).not.toHaveBeenCalled();
    raw = saved;
    host.readViewHandoff.mockRejectedValueOnce(new Error("offline"));
    expect(await loadWorkspaceHandoff(generation)).toBe(false);
    tabs.openTab("/overview");
    cancelWorkspaceResume();
    expect(prepareResume("/overview", next, "second")).toBe(false);
    expect(raw).toBe(saved);
    host.readViewHandoff.mockResolvedValueOnce({ status: "ok", data: { prompt: { page: 2 } } });
    expect(await loadWorkspaceHandoff(generation)).toBe(true);
    expect(unreadWorkspaceGeneration()).toBeNull();
    tabs.closeAllTabs();
    tabs.openTab("/overview");
    expect(prepareResume("/overview", next, "second")).toBe(true);
  } finally {
    cancelWorkspaceResume();
    tabs.closeAllTabs();
    vi.unstubAllGlobals();
  }
});
