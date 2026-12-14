import type { DragEvent } from "react";
import { describe, expect, it, vi } from "vitest";
import { allowNativeDrop, externalFileDropHandlers, indicateNativeFileDrop, takeNativeDrop, unhandledFileDropGuards } from "./native-drag";

function dragEvent(types: string[], files: File[] = [], ownerDocument = {}) {
  const dataset: DOMStringMap = {};
  const currentTarget = {
    ownerDocument,
    dataset,
    removeAttribute: () => { delete dataset.dropTarget; },
  };
  const preventDefault = vi.fn();
  const dataTransfer = { types, files, dropEffect: "none" };
  const event = { currentTarget, dataTransfer, preventDefault } as unknown as DragEvent<HTMLElement>;
  return { event, dataset, dataTransfer, preventDefault };
}

describe("native file drops", () => {
  it("does not treat a path or text drag as an attachment or submit an empty batch", () => {
    const upload = vi.fn();
    const handlers = externalFileDropHandlers(upload, true);
    const text = dragEvent(["text/plain"]);
    handlers.onDragOver(text.event);
    handlers.onDrop(text.event);
    handlers.onDrop(dragEvent(["Files"]).event);
    expect(text.preventDefault).not.toHaveBeenCalled();
    expect(upload).not.toHaveBeenCalled();
  });

  it("offers a copy for valid attachment drops and clears the target at drop time", () => {
    const upload = vi.fn();
    const file = new File(["hello"], "hello.txt");
    const target = dragEvent(["Files"], [file]);
    const handlers = externalFileDropHandlers(upload, true);
    handlers.onDragOver(target.event);
    expect(target.dataTransfer.dropEffect).toBe("copy");
    expect(target.dataset.dropTarget).toBe("inside");
    handlers.onDrop(target.event);
    expect(target.dataset.dropTarget).toBeUndefined();
    expect(upload).toHaveBeenCalledExactlyOnceWith([file]);
  });

  it("blocks browser navigation for files outside an enabled attachment target", () => {
    const file = new File(["hello"], "hello.txt");
    const target = dragEvent(["Files"], [file]);
    const upload = vi.fn();
    const handlers = externalFileDropHandlers(upload, false);
    handlers.onDragOver(target.event);
    handlers.onDrop(target.event);
    expect(target.dataTransfer.dropEffect).toBe("none");
    expect(target.dataset.dropTarget).toBeUndefined();
    expect(upload).not.toHaveBeenCalled();
    expect(target.preventDefault).toHaveBeenCalledTimes(2);

    const shell = dragEvent(["Files"], [file]);
    unhandledFileDropGuards.onDragOver(shell.event);
    unhandledFileDropGuards.onDrop(shell.event);
    expect(shell.preventDefault).toHaveBeenCalledTimes(2);
  });

  it("shows the native editor's file target without suppressing its insertion caret", () => {
    const editor = dragEvent(["Files"]);
    Object.defineProperty(editor.event, "target", { value: { isContentEditable: true } });
    indicateNativeFileDrop(editor.event, true);
    unhandledFileDropGuards.onDragOver(editor.event);
    expect(editor.dataset.dropTarget).toBe("inside");
    expect(editor.preventDefault).not.toHaveBeenCalled();

    indicateNativeFileDrop(editor.event, false);
    expect(editor.dataset.dropTarget).toBeUndefined();
  });

  it("moves the target highlight when a terminal entry crosses drop areas", () => {
    const type = "application/x-tools-entry-ref";
    const ownerDocument = {};
    const folder = dragEvent([type], [], ownerDocument);
    const terminal = dragEvent([type], [], ownerDocument);
    expect(allowNativeDrop(folder.event, type, "move")).toBe(true);
    expect(folder.dataset.dropTarget).toBe("inside");
    expect(allowNativeDrop(terminal.event, type, "copy")).toBe(true);
    expect(folder.dataset.dropTarget).toBeUndefined();
    expect(terminal.dataTransfer.dropEffect).toBe("copy");
    expect(takeNativeDrop(terminal.event, type)).toBe(true);
    expect(terminal.dataset.dropTarget).toBeUndefined();
  });
});
