import { act, type ComponentProps } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createCommitHost } from "../../../test/react-commit-host";
import type { ConfirmDialog } from "../ui/ConfirmDialog";
import type { WindowCloseDisposition } from "../../lib/ipc/bindings";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { usePageMetadata } from "../../lib/workspace-resources";
import { createResumeTransaction } from "../../lib/workspace-resume";
import { WorkspaceProtectionProvider, useProtectWorkspace } from "./WorkspaceProtection";

const host = vi.hoisted(() => ({
  hide: vi.fn<() => Promise<WindowCloseDisposition>>(),
  requestApplicationClose: vi.fn(),
}));
vi.mock("../../lib/ipc/bindings", () => ({ commands: host }));
vi.mock("../../lib/window-residency", () => ({ useWindowResidency: () => host.hide }));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...await original<typeof import("@tauri-apps/api/core")>(), isTauri: () => true,
}));
let close: (guard: string) => Promise<void>;
vi.mock("../../lib/window-close-guard", async (original) => ({
  ...await original<typeof import("../../lib/window-close-guard")>(),
  createWindowCloseGuardLifecycle: () => (handler: typeof close) => { close = handler; },
}));
let prompt: ComponentProps<typeof ConfirmDialog>;
vi.mock("../ui/ConfirmDialog", () => ({
  ConfirmDialog: (next: typeof prompt) => { prompt = next; return null; },
}));

const storage = new Map<string, string>();
const discard = vi.fn();
const cloudSave = vi.fn();
const otherSave = vi.fn();
const doc = { libraryId: crypto.randomUUID(), id: crypto.randomUUID(), revision: crypto.randomUUID(), waitingForSync: false };
beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("localStorage", {
    setItem: (key: string, value: string) => storage.set(key, value),
    getItem: (key: string) => storage.get(key) ?? null,
    removeItem: (key: string) => storage.delete(key),
  });
  host.hide.mockResolvedValue({ hidden: false, generation: null, updateInstallId: "verified" });
  host.requestApplicationClose.mockResolvedValue({ status: "ok", data: null });
  useWorkspaceTabsStore.getState().openTab("/files/drafts");
  useWorkspaceTabsStore.getState().openTab("/ai/chat");
});
afterEach(() => {
  useWorkspaceTabsStore.getState().closeAllTabs();
  storage.clear();
  vi.unstubAllGlobals();
});

function Editor() {
  usePageMetadata("/files/drafts", "position", { libraryId: doc.libraryId, document: doc, search: "private" });
  useProtectWorkspace("/files/drafts", () => ({ description: "cloud", save: cloudSave, discard }));
  useProtectWorkspace("/ai/chat", () => ({ description: "unsent", save: otherSave, discard }));
  useProtectWorkspace("/terminal/local", () => ({ description: "running", discard }));
  return null;
}
async function mount() {
  const { root } = createCommitHost();
  await act(async () => root.render(<MemoryRouter initialEntries={["/ai/chat"]}>
    <WorkspaceProtectionProvider><Editor /></WorkspaceProtectionProvider>
  </MemoryRouter>));
  return () => act(async () => root.unmount());
}

it("flushes cloud edits, tolerates another save failure and restores only the layout and document reference", async () => {
  const unmount = await mount();
  otherSave.mockRejectedValueOnce(Error("cannot save"));
  let finish!: () => void;
  cloudSave.mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
  try {
    let pending!: Promise<void>;
    await act(async () => { pending = close("guard"); });
    expect(host.requestApplicationClose).not.toHaveBeenCalled();
    await act(async () => { finish(); await pending; });
    expect(prompt.open).toBe(false);
    expect(cloudSave).toHaveBeenCalledOnce();
    expect(otherSave).toHaveBeenCalledOnce();
    expect(discard).not.toHaveBeenCalled();
    expect(host.requestApplicationClose).toHaveBeenCalledExactlyOnceWith("guard", "verified", false);
    const raw = storage.get("toolbox:workspace-resume-v2")!;
    expect(raw).not.toMatch(/private|unsent|running/);
    useWorkspaceTabsStore.getState().closeAllTabs();
    const positions = new Map<string, Map<string, unknown>>();
    const fresh = createResumeTransaction(() => true, positions);
    expect(fresh.restore()).toBe("/ai/chat");
    expect(useWorkspaceTabsStore.getState().tabPaths).toEqual(["/files/drafts", "/ai/chat"]);
    expect(positions.get("/files/drafts")?.get("updateDocument")).toEqual(doc);
    expect(fresh.confirm()).toBe(true);
    expect(storage.has("toolbox:workspace-resume-v2")).toBe(false);
  } finally { await unmount(); }
});

it("keeps a failed cloud save editable and cancels the snapshot on handoff rejection", async () => {
  const unmount = await mount();
  try {
    cloudSave.mockRejectedValueOnce(Error("save"));
    await act(async () => { await expect(close("guard")).rejects.toThrow("save"); });
    expect(host.requestApplicationClose).not.toHaveBeenCalled();
    host.requestApplicationClose.mockResolvedValueOnce({ status: "error", error: Error("handoff") });
    await act(async () => { await expect(close("guard")).rejects.toThrow("handoff"); });
    expect(storage.has("toolbox:workspace-resume-v2")).toBe(false);
    expect(discard).not.toHaveBeenCalled();
  } finally { await unmount(); }
});

it("keeps ordinary close protection and never stages an update for it", async () => {
  const unmount = await mount();
  host.hide.mockResolvedValueOnce({ hidden: false, generation: null, updateInstallId: null });
  try {
    await act(async () => { void close("guard"); });
    expect(prompt.open).toBe(true);
    await act(async () => prompt.onOpenChange(false));
    expect(host.requestApplicationClose).not.toHaveBeenCalled();
    expect(discard).not.toHaveBeenCalled();
  } finally { await unmount(); }
});
