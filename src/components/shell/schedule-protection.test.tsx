import { act, StrictMode } from "react";
import { MemoryRouter } from "react-router-dom";
import { expect, it, vi } from "vitest";
import { createCommitHost } from "../../../test/react-commit-host";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { cancelWorkspaceResume, isWorkspaceResumeReady, prepareResume, usePageMetadata, useScheduleHandoff, useWorkspaceLeases } from "../../lib/workspace-resources";
import { plannerDraft } from "../../features/schedule/handoff";
import { instance, make } from "../../features/schedule/model";
import type { PlannerEditHandoff, PlannerHandoff } from "../../lib/ipc/bindings";
import { WorkspaceProtectionProvider, useProtectWorkspace, useWorkspaceProtection } from "./WorkspaceProtection";

const storage = vi.hoisted(() => ({ storeViewHandoff: vi.fn(), releaseViewHandoff: vi.fn(), requestApplicationClose: vi.fn() }));
vi.mock("../../lib/ipc/bindings", () => ({ commands: storage }));
let canHibernate: () => boolean;
let exitRestored: (id: string) => void;
vi.mock("../../lib/window-residency", () => ({
  useWindowResidency: (_path: unknown, clear: () => boolean, _active: boolean, onExit: (id: string) => void) => {
    canHibernate = clear;
    exitRestored = onExit;
    return vi.fn();
  },
}));
type Prompt = { open: boolean; onOpenChange: (open: boolean) => void; onConfirm: () => Promise<void> };
let prompt: Prompt;
vi.mock("../ui/ConfirmDialog", () => ({
  ConfirmDialog: (next: Prompt) => { prompt = next; return null; },
}));

it("only the exact schedule draft may request a handoff, and exit still requires explicit discard", async () => {
  const tabs = useWorkspaceTabsStore.getState();
  tabs.openTab("/schedule");
  const item = make("group", "2026-12-26");
  const draft = plannerDraft(instance(item, item.start, 0), item, "private title", [], "a".repeat(64))!;
  const discard = vi.fn(), exit = vi.fn();
  let close!: () => Promise<boolean>;
  let attached: readonly string[] = [];
  let raw = "";
  storage.requestApplicationClose.mockResolvedValue({ status: "ok", data: null });
  storage.releaseViewHandoff.mockResolvedValue({ status: "ok", data: true });
  storage.storeViewHandoff.mockResolvedValue({ status: "ok", data: crypto.randomUUID() });
  const generation = crypto.randomUUID();
  vi.stubGlobal("localStorage", {
    setItem: (_key: string, value: string) => { raw = value; },
    getItem: () => raw, removeItem: () => { raw = ""; },
  });
  const { root } = createCommitHost();
  function Consumer({ position, extra }: { position: PlannerEditHandoff; extra: boolean }) {
    const protection = useWorkspaceProtection();
    close = () => protection.request(["/schedule"], exit);
    usePageMetadata<PlannerHandoff>("/schedule", "position", {
      source: "personal", view: "日", anchor: item.start, filter: "", fold: {}, status: 0,
      sidebar: true, sidebarWidth: null, rail: true, query: "", edit: position,
    });
    useProtectWorkspace("/schedule", () => ({ description: "draft", discard, preserveOnHibernate: draft, recovered: position }));
    useScheduleHandoff(draft, position);
    attached = useWorkspaceLeases();
    useProtectWorkspace("/schedule", () => extra ? { description: "other", discard } : null);
    return null;
  }
  const render = (position: PlannerEditHandoff, extra = false) => act(async () =>
    root.render(<StrictMode><MemoryRouter initialEntries={["/schedule"]}>
      <WorkspaceProtectionProvider><Consumer position={position} extra={extra} /></WorkspaceProtectionProvider>
    </MemoryRouter></StrictMode>));
  try {
    await render({ ...draft });
    expect(canHibernate()).toBe(false);
    await render(draft, true);
    expect(canHibernate()).toBe(false);
    await render(draft);
    expect(canHibernate()).toBe(true);
    expect(attached).toContain("/schedule");
    expect(prepareResume("/schedule", generation, "window")).toBe(false);
    expect(attached).toContain("/schedule");
    await act(async () => {});
    await act(async () => { expect(prepareResume("/schedule", generation, "window")).toBe(true); });
    expect(attached).not.toContain("/schedule");
    expect(raw).not.toContain("private title");
    expect(prepareResume("/schedule", crypto.randomUUID(), "new")).toBe(false);
    expect(isWorkspaceResumeReady()).toBe(true);
    await act(async () => { exitRestored("guard"); });
    expect(prompt.open).toBe(true);
    expect(storage.requestApplicationClose).not.toHaveBeenCalled();
    await act(async () => prompt.onOpenChange(false));
    expect(storage.requestApplicationClose).not.toHaveBeenCalled();
    await act(async () => { exitRestored("guard"); });
    await act(async () => prompt.onConfirm());
    expect(storage.requestApplicationClose).toHaveBeenCalledExactlyOnceWith("guard", null, false);
    discard.mockClear();
    let result!: Promise<boolean>;
    await act(async () => { result = close(); });
    expect(prompt.open).toBe(true);
    await act(async () => prompt.onOpenChange(false));
    expect(await result).toBe(false);
    expect(exit).not.toHaveBeenCalled();
    expect(discard).not.toHaveBeenCalled();
    await act(async () => { result = close(); });
    await act(async () => prompt.onConfirm());
    expect(await result).toBe(true);
    expect(exit).toHaveBeenCalledOnce();
    expect(discard).toHaveBeenCalledOnce();
  } finally {
    cancelWorkspaceResume();
    await act(async () => root.unmount());
    tabs.closeAllTabs();
    vi.unstubAllGlobals();
  }
});
