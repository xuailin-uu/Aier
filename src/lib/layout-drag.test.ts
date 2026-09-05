import { describe, expect, it, vi } from "vitest";

import { beginLayoutDrag, isLayoutDragActive, onLayoutDragEnd } from "./layout-drag";

describe("layout drag signal", () => {
  it("reports an active drag until it is released once", () => {
    const onEnd = vi.fn();
    const unsubscribe = onLayoutDragEnd(onEnd);
    expect(isLayoutDragActive()).toBe(false);

    const release = beginLayoutDrag();
    expect(isLayoutDragActive()).toBe(true);
    release();

    expect(isLayoutDragActive()).toBe(false);
    expect(onEnd).toHaveBeenCalledTimes(1);
    unsubscribe();
  });

  it("ends only after the last overlapping drag is released", () => {
    const onEnd = vi.fn();
    const unsubscribe = onLayoutDragEnd(onEnd);

    const first = beginLayoutDrag();
    const second = beginLayoutDrag();
    first();
    expect(isLayoutDragActive()).toBe(true);
    expect(onEnd).not.toHaveBeenCalled();

    second();
    expect(isLayoutDragActive()).toBe(false);
    expect(onEnd).toHaveBeenCalledTimes(1);
    unsubscribe();
  });

  it("ignores a repeated release so it cannot swallow the next drag", () => {
    const onEnd = vi.fn();
    const unsubscribe = onLayoutDragEnd(onEnd);

    const release = beginLayoutDrag();
    release();
    release();
    expect(isLayoutDragActive()).toBe(false);
    expect(onEnd).toHaveBeenCalledTimes(1);

    const next = beginLayoutDrag();
    expect(isLayoutDragActive()).toBe(true);
    next();
    expect(onEnd).toHaveBeenCalledTimes(2);
    unsubscribe();
  });

  it("stops notifying an unsubscribed listener", () => {
    const onEnd = vi.fn();
    onLayoutDragEnd(onEnd)();

    beginLayoutDrag()();
    expect(onEnd).not.toHaveBeenCalled();
    expect(isLayoutDragActive()).toBe(false);
  });
});
