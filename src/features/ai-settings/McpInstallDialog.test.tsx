import { act, StrictMode } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { createCommitHost } from "../../../test/react-commit-host";
import { getWorkspaceResourceCounts, settingsBlocker, WorkspacePaneContext } from "../../lib/workspace-resources";
import { McpInstallPanel } from "./McpInstallDialog";

const commands = vi.hoisted(() => ({
  prepareMcpPluginInstall: vi.fn(),
  cancelMcpPluginOperation: vi.fn(),
  installMcpPlugin: vi.fn(),
}));
vi.mock("../../lib/ipc/bindings", () => ({ commands }));
vi.mock("../../components/ui", () => ({ ElementButton: () => null }));

afterEach(() => {
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

it.each(["pending", "settled"])("StrictMode 安装预检只发一次，隐藏保留同一操作，显式关闭时按状态取消 %s", async state => {
  const { root } = createCommitHost();
  const path = "/settings/ai/mcp-market";
  let finish!: () => void;
  const installed = vi.fn();
  commands.prepareMcpPluginInstall.mockImplementation(() =>
    new Promise(resolve => {
      finish = () => resolve({ status: "ok", data: { existingPluginId: "known" } });
    }));
  const render = (pane: "settings" | "retained") => act(async () => {
    root.render(<StrictMode>
      <WorkspacePaneContext.Provider value={{ path, pane }}>
        <McpInstallPanel identifier="@example/server" displayName={pane} onClose={vi.fn()} onManage={vi.fn()} onInstalled={installed} />
      </WorkspacePaneContext.Provider>
    </StrictMode>);
  });
  try {
    await render("settings");
    expect(commands.prepareMcpPluginInstall).toHaveBeenCalledTimes(1);
    const operation = commands.prepareMcpPluginInstall.mock.calls[0]![0];
    await render("retained");
    expect(settingsBlocker(path)).toBe("pending");
    expect(commands.prepareMcpPluginInstall).toHaveBeenCalledTimes(1);
    expect(commands.cancelMcpPluginOperation).not.toHaveBeenCalled();
    if (state === "settled") {
      await act(async () => finish());
      expect(settingsBlocker(path)).toBe("dirty");
    }
    await act(() => root.render(null));
    if (state === "pending") {
      expect(commands.cancelMcpPluginOperation).toHaveBeenCalledExactlyOnceWith(operation.ownerId);
      expect(getWorkspaceResourceCounts().pending).toBe(1);
      await act(async () => finish());
    } else {
      expect(commands.cancelMcpPluginOperation).not.toHaveBeenCalled();
    }
    expect(getWorkspaceResourceCounts()).toMatchObject({ pending: 0, dirty: 0 });
    expect(installed).not.toHaveBeenCalled();
    expect(commands.installMcpPlugin).not.toHaveBeenCalled();
  } finally { await act(() => root.unmount()); }
});
