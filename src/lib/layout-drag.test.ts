import { describe, expect, it, vi } from "vitest";

import { beginLayoutDrag, isLayoutDragActive, onLayoutDragEnd, trackLayoutDrag } from "./layout-drag";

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

describe("layout pointer drag", () => {
  function separatorFixture() {
    const view = new EventTarget();
    const target = Object.assign(new EventTarget(), {
      ownerDocument: { defaultView: view },
      dataset: {} as DOMStringMap,
      setPointerCapture: vi.fn(),
      hasPointerCapture: vi.fn(() => true),
      releasePointerCapture: vi.fn(),
    });
    const pointerEvent = (type: string, pointerId: number) => Object.assign(new Event(type), { pointerId });
    return { view, target, separator: target as unknown as HTMLElement, pointerEvent };
  }

  it("handles only the active pointer and releases capture once on pointerup", () => {
    const { view, target, separator, pointerEvent } = separatorFixture();
    const onMove = vi.fn();
    const onFinish = vi.fn();
    const release = trackLayoutDrag(separator, 7, { onMove, onFinish });
    expect(target.setPointerCapture).toHaveBeenCalledWith(7);
    view.dispatchEvent(pointerEvent("pointermove", 8));
    view.dispatchEvent(pointerEvent("pointerup", 8));
    expect(onMove).not.toHaveBeenCalled();
    expect(isLayoutDragActive()).toBe(true);

    view.dispatchEvent(pointerEvent("pointermove", 7));
    view.dispatchEvent(pointerEvent("pointerup", 7));
    release();
    expect(onMove).toHaveBeenCalledTimes(1);
    expect(onFinish).toHaveBeenCalledTimes(1);
    expect(target.releasePointerCapture).toHaveBeenCalledTimes(1);
    expect(target.dataset.layoutResizing).toBeUndefined();
    expect(isLayoutDragActive()).toBe(false);
  });

  it("cancels on lost capture and removes all following pointer listeners", () => {
    const { view, target, separator, pointerEvent } = separatorFixture();
    const onCancel = vi.fn();
    const onFinish = vi.fn();
    const release = trackLayoutDrag(separator, 3, { onCancel, onFinish });
    target.dispatchEvent(pointerEvent("lostpointercapture", 3));
    view.dispatchEvent(pointerEvent("pointerup", 3));
    view.dispatchEvent(new Event("blur"));
    release();
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onFinish).not.toHaveBeenCalled();
    expect(isLayoutDragActive()).toBe(false);
  });
});
