import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useWorkspaceTabsStore } from "../stores/workspace-tabs-store";
import { workspaceEmptyPath } from "./workspace-navigation";
import { prepareResume, resumeWorkspace } from "./workspace-resources";

const storage = new Map<string, string>();
beforeEach(() => {
  vi.stubGlobal("localStorage", {
    setItem: (k: string, v: string) => storage.set(k, v),
    getItem: (k: string) => storage.get(k),
    removeItem: (k: string) => storage.delete(k),
  });
});
afterEach(() => {
  storage.clear();
  vi.unstubAllGlobals();
  useWorkspaceTabsStore.setState({ lastWorkPath: workspaceEmptyPath, tabPaths: [], split: null });
});

it("restores the primary system subpage, tab order and split once", () => {
  const tabs = useWorkspaceTabsStore.getState();
  tabs.openTab("/system/ports");
  tabs.openTab("/ai/prompt");
  tabs.splitTab("/ai/prompt", "right");
  tabs.setSplitRatio(44);
  expect(prepareResume("/system/environment")).toBe(true);
  useWorkspaceTabsStore.setState({ tabPaths: [], split: null });
  expect(resumeWorkspace()).toBe("/system/environment");
  expect(useWorkspaceTabsStore.getState().tabPaths).toEqual(["/system/ports", "/ai/prompt"]);
  expect(useWorkspaceTabsStore.getState().split).toEqual({ path: "/ai/prompt", direction: "right", ratio: 44 });
  expect(resumeWorkspace()).toBe(workspaceEmptyPath);
});

it("keeps settings resident and ignores corrupted or foreign resume state", () => {
  expect(prepareResume("/settings/ai/general")).toBe(false);
  expect(storage.size).toBe(0);
  for (const raw of ["{", "x".repeat(2049), JSON.stringify({ tabPaths: ["/ai/chat", "https://example.invalid"] })]) {
    storage.set("toolbox:workspace-resume-v1", raw);
    expect(resumeWorkspace()).toBe(workspaceEmptyPath);
    expect(useWorkspaceTabsStore.getState().tabPaths).toEqual([]);
    expect(storage.size).toBe(0);
  }
  vi.stubGlobal("localStorage", null);
  expect(prepareResume("/files/explorer")).toBe(false);
});
