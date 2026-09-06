import { describe, expect, it, vi } from "vitest";

import { TerminalOutputAcknowledger } from "./terminal-output-acknowledger";

describe("TerminalOutputAcknowledger", () => {
  it("acknowledges only complete 5000-character chunks", async () => {
    const send = vi.fn(async () => undefined);
    const acknowledger = new TerminalOutputAcknowledger(send);

    acknowledger.parsed("session", 4_999);
    expect(send).not.toHaveBeenCalled();
    acknowledger.parsed("session", "😀".length);
    expect(send).toHaveBeenCalledOnce();
    expect(send).toHaveBeenCalledWith("session", 5_000);
    await Promise.resolve();
  });

  it("keeps one IPC in flight and caps each acknowledgement", async () => {
    const completions: Array<() => void> = [];
    const send = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          completions.push(resolve);
        }),
    );
    const acknowledger = new TerminalOutputAcknowledger(send);

    acknowledger.parsed("session", 250_000);
    expect(send).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenLastCalledWith("session", 100_000);

    completions.shift()?.();
    await Promise.resolve();
    expect(send).toHaveBeenCalledTimes(2);
    expect(send).toHaveBeenLastCalledWith("session", 100_000);

    completions.shift()?.();
    await Promise.resolve();
    expect(send).toHaveBeenCalledTimes(3);
    expect(send).toHaveBeenLastCalledWith("session", 50_000);
  });

  it("drops unsent acknowledgements when disposed", async () => {
    let finish: (() => void) | undefined;
    const send = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    const acknowledger = new TerminalOutputAcknowledger(send);

    acknowledger.parsed("session", 10_000);
    acknowledger.dispose();
    finish?.();
    await Promise.resolve();
    expect(send).toHaveBeenCalledTimes(1);
  });
});
