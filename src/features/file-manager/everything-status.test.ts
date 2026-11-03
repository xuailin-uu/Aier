import { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commands, events, type EverythingStatus } from "../../lib/ipc/bindings";
import { everythingStatusQueryKey, observeEverythingStatus } from "./everything-status";

vi.mock("../../lib/ipc/bindings", () => ({
  commands: { getEverythingStatus: vi.fn() },
  events: { everythingStatusChanged: { listen: vi.fn() } },
}));
const status: EverythingStatus = { availability: "ready", serviceState: "running", transport: "sdk3", version: null, canSearch: true, canRetry: false, cleanupWarning: null, message: null };
let notify: Parameters<typeof events.everythingStatusChanged.listen>[0];
let unlisten = vi.fn<() => void>();
let client: QueryClient;
let cleanup: (() => void) | undefined;
beforeEach(() => {
  client = new QueryClient(); unlisten = vi.fn<() => void>();
  vi.mocked(commands.getEverythingStatus).mockReset().mockResolvedValue({ status: "ok", data: status });
  vi.mocked(events.everythingStatusChanged.listen).mockReset().mockImplementation(async callback => { notify = callback; return unlisten; });
});
afterEach(() => { cleanup?.(); cleanup = undefined; client.clear(); });
const changed = (sequence: number, value = status) => notify({ id: 1, event: "everything-status-changed", payload: { sequence, status: value } });
const settle = async () => { await Promise.resolve(); await Promise.resolve(); await Promise.resolve(); };

describe("Everything state notifications", () => {
  it("applies the event snapshot without creating another status request or notification loop", async () => {
    cleanup = observeEverythingStatus(client, new EventTarget()); changed(1); await settle();
    expect(client.getQueryData(everythingStatusQueryKey)).toEqual(status);
    expect(commands.getEverythingStatus).not.toHaveBeenCalled();
    changed(1, { ...status, canSearch: false }); await settle();
    expect(client.getQueryData(everythingStatusQueryKey)).toEqual(status);
  });
  it("coalesces focus probes and refuses to overwrite a newer event with an old response", async () => {
    let finish!: (value: { status: "ok"; data: EverythingStatus }) => void;
    vi.mocked(commands.getEverythingStatus).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    const target = new EventTarget(); cleanup = observeEverythingStatus(client, target);
    target.dispatchEvent(new Event("focus")); target.dispatchEvent(new Event("focus"));
    expect(commands.getEverythingStatus).toHaveBeenCalledExactlyOnceWith(true);
    changed(2); await settle(); finish({ status: "ok", data: { ...status, canSearch: false } }); await settle();
    expect(client.getQueryData(everythingStatusQueryKey)).toEqual(status);
  });
  it("removes late listeners and ignores events and focus after disposal", async () => {
    const target = new EventTarget(); cleanup = observeEverythingStatus(client, target);
    cleanup(); cleanup(); changed(1); target.dispatchEvent(new Event("focus")); await settle();
    expect(unlisten).toHaveBeenCalledOnce();
    expect(commands.getEverythingStatus).not.toHaveBeenCalled();
    expect(client.getQueryData(everythingStatusQueryKey)).toBeUndefined();
  });
});
