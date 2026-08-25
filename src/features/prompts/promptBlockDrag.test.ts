import { describe, expect, it } from "vitest";

import { bindPointerDragBridge } from "./promptBlockDrag";

class TestPointerEvent extends Event {
  readonly button: number;
  readonly clientX: number;
  readonly clientY: number;
  readonly pointerId: number;

  constructor(
    type: string,
    { button = 0, clientX, clientY, pointerId = 1 }: {
      button?: number;
      clientX: number;
      clientY: number;
      pointerId?: number;
    },
  ) {
    super(type, { bubbles: true, cancelable: true });
    this.button = button;
    this.clientX = clientX;
    this.clientY = clientY;
    this.pointerId = pointerId;
  }
}

class TestDragEvent extends Event {
  readonly clientX: number;
  readonly clientY: number;
  readonly dataTransfer: TestDataTransfer;

  constructor(
    type: string,
    pointer: TestPointerEvent,
    dataTransfer: TestDataTransfer,
  ) {
    super(type, { bubbles: true, cancelable: true });
    this.clientX = pointer.clientX;
    this.clientY = pointer.clientY;
    this.dataTransfer = dataTransfer;
  }
}

class TestDataTransfer {
  dropEffect: DataTransfer["dropEffect"] = "none";
}

class TestElement extends EventTarget {
  readonly capturedPointers = new Set<number>();

  getBoundingClientRect() {
    return {
      bottom: 200,
      height: 200,
      left: 0,
      right: 200,
      top: 0,
      width: 200,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    } as DOMRect;
  }

  hasPointerCapture(pointerId: number) {
    return this.capturedPointers.has(pointerId);
  }

  releasePointerCapture(pointerId: number) {
    this.capturedPointers.delete(pointerId);
  }

  setPointerCapture(pointerId: number) {
    this.capturedPointers.add(pointerId);
  }
}

function pointerEvent(
  type: string,
  clientX: number,
  clientY: number,
) {
  return new TestPointerEvent(type, { clientX, clientY });
}

describe("bindPointerDragBridge", () => {
  it("drives Milkdown's drag lifecycle after the movement threshold", () => {
    const control = new TestElement();
    const editor = new TestElement();
    const events: string[] = [];
    let dragging = false;

    control.addEventListener("dragstart", () => {
      dragging = true;
      events.push("dragstart");
    });
    control.addEventListener("dragend", () => {
      dragging = false;
      events.push("dragend");
    });
    for (const type of ["dragenter", "dragover", "drop"]) {
      editor.addEventListener(type, () => events.push(type));
    }

    const unbind = bindPointerDragBridge({
      control: control as unknown as HTMLElement,
      createDataTransfer: () => new TestDataTransfer() as unknown as DataTransfer,
      createDragEvent: (type, event, dataTransfer) => new TestDragEvent(
        type,
        event as unknown as TestPointerEvent,
        dataTransfer as unknown as TestDataTransfer,
      ) as unknown as DragEvent,
      editor: editor as unknown as HTMLElement,
      isDisabled: () => false,
      isDragging: () => dragging,
    });

    control.dispatchEvent(pointerEvent("pointerdown", 20, 20));
    control.dispatchEvent(pointerEvent("pointermove", 22, 22));
    expect(events).toEqual([]);

    control.dispatchEvent(pointerEvent("pointermove", 30, 30));
    expect(events).toEqual(["dragstart", "dragenter", "dragover"]);

    control.dispatchEvent(pointerEvent("pointerup", 80, 120));
    expect(events).toEqual(["dragstart", "dragenter", "dragover", "drop", "dragend"]);
    expect(control.capturedPointers.size).toBe(0);

    unbind();
  });

  it("aborts when Milkdown cannot create a dragging selection", () => {
    const control = new TestElement();
    const editor = new TestElement();
    const editorEvents: string[] = [];
    editor.addEventListener("dragenter", () => editorEvents.push("dragenter"));

    const unbind = bindPointerDragBridge({
      control: control as unknown as HTMLElement,
      createDataTransfer: () => new TestDataTransfer() as unknown as DataTransfer,
      createDragEvent: (type, event, dataTransfer) => new TestDragEvent(
        type,
        event as unknown as TestPointerEvent,
        dataTransfer as unknown as TestDataTransfer,
      ) as unknown as DragEvent,
      editor: editor as unknown as HTMLElement,
      isDisabled: () => false,
      isDragging: () => false,
    });

    control.dispatchEvent(pointerEvent("pointerdown", 20, 20));
    control.dispatchEvent(pointerEvent("pointermove", 40, 40));

    expect(editorEvents).toEqual([]);
    expect(control.capturedPointers.size).toBe(0);
    unbind();
  });
});
