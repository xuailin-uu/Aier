import { beforeEach, describe, expect, it, vi } from "vitest";
import { isTauri } from "@tauri-apps/api/core";
import { commands } from "../../lib/ipc/bindings";
import { createMcpMarketPreauthentication } from "./preload";

vi.mock("@tauri-apps/api/core", () => ({ isTauri: vi.fn() }));
vi.mock("../../lib/ipc/bindings", () => ({
  commands: { authenticateMcpMarket: vi.fn(), cancelMcpMarket: vi.fn() },
}));

beforeEach(() => {
  vi.mocked(isTauri).mockReturnValue(true);
  vi.mocked(commands.authenticateMcpMarket).mockReset();
  vi.mocked(commands.cancelMcpMarket).mockReset();
  vi.mocked(commands.cancelMcpMarket).mockResolvedValue({ status: "ok", data: null });
});

describe("settings-entry MCP preauthentication", () => {
  it("does nothing in browser-only previews", async () => {
    vi.mocked(isTauri).mockReturnValue(false);
    await createMcpMarketPreauthentication().start();
    expect(commands.authenticateMcpMarket).not.toHaveBeenCalled();
  });

  it("coalesces repeated clicks until authentication finishes", async () => {
    let finish!: (result: { status: "ok"; data: null }) => void;
    vi.mocked(commands.authenticateMcpMarket).mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    const preauthentication = createMcpMarketPreauthentication();
    const first = preauthentication.start();
    const second = preauthentication.start();
    expect(first).toBe(second);
    expect(commands.authenticateMcpMarket).toHaveBeenCalledOnce();
    finish({ status: "ok", data: null });
    await first;
    await preauthentication.cancel();
    expect(commands.cancelMcpMarket).not.toHaveBeenCalled();
  });

  it("keeps preauthentication failure silent and allows a later click to retry", async () => {
    vi.mocked(commands.authenticateMcpMarket).mockRejectedValue(new Error("network unavailable"));
    const preauthentication = createMcpMarketPreauthentication();
    await expect(preauthentication.start()).resolves.toBeUndefined();
    vi.mocked(commands.authenticateMcpMarket).mockResolvedValue({ status: "ok", data: null });
    await expect(preauthentication.start()).resolves.toBeUndefined();
    expect(commands.authenticateMcpMarket).toHaveBeenCalledTimes(2);
  });

  it("cancels only its own request and waits for the in-flight operation to finish", async () => {
    let finish!: (result: { status: "ok"; data: null }) => void;
    vi.mocked(commands.authenticateMcpMarket).mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    const preauthentication = createMcpMarketPreauthentication();
    const active = preauthentication.start();
    const cleanup = preauthentication.cancel();
    expect(commands.cancelMcpMarket).toHaveBeenCalledWith(vi.mocked(commands.authenticateMcpMarket).mock.calls[0]?.[0]);
    expect(preauthentication.start()).toBe(active);
    finish({ status: "ok", data: null });
    await cleanup;
    await active;
    expect(commands.cancelMcpMarket).toHaveBeenCalledOnce();
  });
});
