import { act, StrictMode } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { createCommitHost } from "../../../test/react-commit-host";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import {
  getWorkspaceResourceCounts, prepareResume, useSettingsResidency, useWorkspaceLocation,
} from "../../lib/workspace-resources";
import { useUsageModelSelection } from "./usage-model-selection";

const path = "/settings/ai/usage";
const models = ["historical-alias", "private-display-name"];

afterEach(() => {
  vi.unstubAllGlobals();
  useWorkspaceTabsStore.getState().closeAllTabs();
});

it("筛选只保存对照摘要，迟到响应不能覆盖新选择，恢复等待可用列表并按名称匹配", async () => {
  const { root } = createCommitHost();
  const records = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => records.get(key) ?? null,
    setItem: (key: string, value: string) => records.set(key, value),
  });
  useWorkspaceTabsStore.getState().openTab("/api");
  let late!: () => void;
  const digest = vi.fn(async (_method: string, bytes: Uint8Array) => {
    if (new TextDecoder().decode(bytes) === models[0]) return new Uint8Array(32).fill(1).buffer;
    return new Uint8Array(32).fill(2).buffer;
  });
  digest.mockImplementationOnce(() => new Promise(resolve => {
    late = () => resolve(new Uint8Array(32).fill(1).buffer);
  }));
  vi.stubGlobal("crypto", { subtle: { digest } });
  let selection!: ReturnType<typeof useUsageModelSelection>;
  function Page({ ready }: { ready: boolean }) {
    useWorkspaceLocation(path);
    useSettingsResidency(path, "clean");
    selection = useUsageModelSelection(ready ? models : undefined);
    return null;
  }
  const render = (ready: boolean) => act(async () => root.render(<StrictMode><Page ready={ready} /></StrictMode>));
  try {
    await render(true);
    await act(async () => selection[1](models[0]!));
    expect(getWorkspaceResourceCounts().dirty).toBe(1);
    expect(prepareResume(path)).toBe(false);
    await act(async () => selection[1](models[1]!));
    await act(async () => late());
    expect(prepareResume(path)).toBe(true);
    const raw = records.get("toolbox:workspace-resume-v2")!;
    expect(raw).not.toContain(models[1]);
    expect(JSON.parse(raw).position.modelKey).toBe("02".repeat(32));
    await act(() => root.render(null));
    await render(false);
    expect(selection[0]).toBeUndefined();
    await render(true);
    expect(selection[0]).toBe(models[1]);
    await act(async () => selection[1](null));
    expect(prepareResume(path)).toBe(true);
    expect(JSON.parse(records.get("toolbox:workspace-resume-v2")!).position.modelKey).toBe(null);
  } finally { await act(() => root.unmount()); }
});
