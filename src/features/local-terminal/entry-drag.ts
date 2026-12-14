import type { DragEvent } from "react";
import { allowNativeDrop, previewNativeDrag, takeNativeDrop } from "../../lib/native-drag";

const entryTransferType = "application/x-tools-entry-ref";

export function dragTerminalEntry(event: DragEvent<HTMLElement>, entryRef: string, name: string) {
  event.dataTransfer.effectAllowed = "copyMove";
  event.dataTransfer.setData(entryTransferType, entryRef);
  previewNativeDrag(event, name);
}

export function allowTerminalEntryDrop(event: DragEvent<HTMLElement>, effect: "move" | "copy") {
  return allowNativeDrop(event, entryTransferType, effect);
}

export function takeTerminalEntryDrop(event: DragEvent<HTMLElement>): string {
  return takeNativeDrop(event, entryTransferType) ? event.dataTransfer.getData(entryTransferType) : "";
}
