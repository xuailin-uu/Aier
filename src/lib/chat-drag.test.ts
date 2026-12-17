import type { DragEvent } from "react";
import { expect, it, vi } from "vitest";
import { beginChatDrag, codeDrag, composerDropHandlers, endChatDrag, fileDrag } from "./chat-drag";

vi.mock("./native-drag", async importOriginal => ({
  ...await importOriginal<typeof import("./native-drag")>(),
  previewNativeDrag: vi.fn(),
}));

function transfer() {
  const values = new Map<string, string>();
  const event = {
    currentTarget: { ownerDocument: {}, dataset: {}, removeAttribute: vi.fn() },
    preventDefault: vi.fn(),
    stopPropagation: vi.fn(),
    dataTransfer: {
      get types() { return [...values.keys()]; },
      getData: (type: string) => values.get(type),
      setData: (type: string, value: string) => values.set(type, value),
      clearData: () => values.clear(),
    },
  } as unknown as DragEvent<HTMLElement>;
  return { event, values };
}

it("keeps the selection private and consumes it exactly once", () => {
  const { event, values } = transfer();
  const insert = vi.fn();
  const target = composerDropHandlers(vi.fn(), insert, true);
  beginChatDrag(event, "selected", { text: "  private\n" });
  expect([...values.values()]).toEqual([expect.stringMatching(/^[a-f0-9-]{36}$/u)]);
  target.onDragOver(event);
  expect(event.dataTransfer.dropEffect).toBe("copy");
  target.onDrop(event);
  target.onDrop(event);
  expect(insert).toHaveBeenCalledExactlyOnceWith("  private\n");
});

it.each(["cancel", "forged", "disabled", "another document"])("rejects a %s drag before reading", mode => {
  const { event, values } = transfer();
  const load = vi.fn();
  const upload = vi.fn();
  fileDrag("private", load).onDragStartCapture(event);
  if (mode === "cancel") endChatDrag(event);
  if (mode === "forged") values.forEach((_, key) => values.set(key, "forged"));
  if (mode === "another document") Object.defineProperty(event.currentTarget, "ownerDocument", { value: {} });
  composerDropHandlers(upload, vi.fn(), mode !== "disabled").onDrop(event);
  expect(upload).not.toHaveBeenCalled();
  expect(load).not.toHaveBeenCalled();
});

it("creates a code attachment only on drop and preserves indentation", async () => {
  const { event } = transfer();
  const upload = vi.fn();
  codeDrag("python", "  return 1\n").onDragStartCapture(event);
  composerDropHandlers(upload, vi.fn(), true).onDrop(event);
  const file: File = await upload.mock.calls[0]![0]();
  expect(file.name).toBe("code.py");
  expect(await file.text()).toBe("  return 1\n");
});
