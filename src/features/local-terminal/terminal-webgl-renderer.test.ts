import { describe, expect, it, vi } from "vitest";

import { TerminalWebglRenderer, type WebglAvailability } from "./terminal-webgl-renderer";

describe("TerminalWebglRenderer", () => {
  it("loads only once and disposes the renderer after context loss", async () => {
    let loseContext: (() => void) | undefined;
    const contextDisposable = { dispose: vi.fn() };
    const addon = {
      activate: vi.fn(),
      dispose: vi.fn(),
      onContextLoss: (listener: () => void) => {
        loseContext = listener;
        return contextDisposable;
      },
    };
    const factory = vi.fn(async () => addon);
    const terminal = { loadAddon: vi.fn() };
    const changed = vi.fn();
    const renderer = new TerminalWebglRenderer(
      terminal,
      changed,
      factory,
      { unavailable: false },
    );

    renderer.load();
    renderer.load();
    await Promise.resolve();
    expect(factory).toHaveBeenCalledOnce();
    expect(terminal.loadAddon).toHaveBeenCalledWith(addon);
    expect(changed).toHaveBeenCalledTimes(1);

    loseContext?.();
    expect(contextDisposable.dispose).toHaveBeenCalledOnce();
    expect(addon.dispose).toHaveBeenCalledOnce();
    expect(changed).toHaveBeenCalledTimes(2);
  });

  it("marks WebGL unavailable after activation fails and keeps DOM fallback", async () => {
    const availability: WebglAvailability = { unavailable: false };
    const addon = {
      activate: vi.fn(),
      dispose: vi.fn(),
      onContextLoss: vi.fn(),
    };
    const factory = vi.fn(async () => addon);
    const terminal = {
      loadAddon: vi.fn(() => {
        throw new Error("webgl unavailable");
      }),
    };
    const changed = vi.fn();
    const renderer = new TerminalWebglRenderer(
      terminal,
      changed,
      factory,
      availability,
    );

    renderer.load();
    await Promise.resolve();
    expect(availability.unavailable).toBe(true);
    expect(addon.dispose).toHaveBeenCalledOnce();
    expect(changed).toHaveBeenCalledOnce();

    const secondFactory = vi.fn(async () => addon);
    new TerminalWebglRenderer(terminal, changed, secondFactory, availability).load();
    expect(secondFactory).not.toHaveBeenCalled();
  });
});
