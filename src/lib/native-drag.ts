import type { DragEvent } from "react";

const fileTransferType = "Files";
const dropTargets = new WeakMap<Document, WeakRef<HTMLElement>>();

function clearDropTarget(document: Document) {
  dropTargets.get(document)?.deref()?.removeAttribute("data-drop-target");
  dropTargets.delete(document);
}

function markDropTarget(target: HTMLElement, allowed: boolean) {
  const document = target.ownerDocument;
  const current = dropTargets.get(document)?.deref();
  if (!allowed) {
    if (current === target) clearDropTarget(document);
    return;
  }
  if (current === target) return;
  clearDropTarget(document);
  target.dataset.dropTarget = "inside";
  dropTargets.set(document, new WeakRef(target));
}

export function indicateNativeFileDrop(event: DragEvent<HTMLElement>, enabled: boolean) {
  // Editable controls can draw their own insertion caret before taking the drop.
  markDropTarget(event.currentTarget, enabled && event.dataTransfer.types.includes(fileTransferType));
}

export function allowNativeDrop(event: DragEvent<HTMLElement>, type: string, effect: DataTransfer["dropEffect"]): boolean {
  if (!event.dataTransfer.types.includes(type)) return false;

  event.preventDefault();
  event.dataTransfer.dropEffect = effect;
  if (effect === "none") clearDropTarget(event.currentTarget.ownerDocument);
  else markDropTarget(event.currentTarget, true);
  return true;
}

export function leaveNativeDrop(event: DragEvent<HTMLElement>) {
  const target = event.currentTarget;
  if (dropTargets.get(target.ownerDocument)?.deref() !== target) return;
  if (event.relatedTarget instanceof Node && target.contains(event.relatedTarget)) return;
  clearDropTarget(target.ownerDocument);
}

export function takeNativeDrop(event: DragEvent<HTMLElement>, type: string): boolean {
  clearDropTarget(event.currentTarget.ownerDocument);
  if (!event.dataTransfer.types.includes(type)) return false;
  event.preventDefault();
  return true;
}

export function previewNativeDrag(event: DragEvent<HTMLElement>, label: string) {
  const document = event.currentTarget.ownerDocument;
  const preview = document.createElement("div");
  const text = document.createElement("span");
  preview.className = "drag-preview drag-preview--native";
  preview.setAttribute("aria-hidden", "true");
  text.textContent = label;
  preview.append(text);
  document.body.append(preview);
  document.defaultView?.requestAnimationFrame(() => preview.remove());
  event.dataTransfer.setDragImage(preview, 12, 16);
}

export function finishNativeDrag(event: DragEvent<HTMLElement>) {
  clearDropTarget(event.currentTarget.ownerDocument);
}

export function externalFileDropHandlers(onFiles: (files: File[]) => void | Promise<void>, enabled: boolean) {
  return {
    onDragOver(event: DragEvent<HTMLElement>) {
      // Reserve OS file drops while disabled too, so a file can't navigate the WebView.
      allowNativeDrop(event, fileTransferType, enabled ? "copy" : "none");
    },
    onDragLeave: leaveNativeDrop,
    onDrop(event: DragEvent<HTMLElement>) {
      if (!takeNativeDrop(event, fileTransferType) || !enabled) return;
      const files = Array.from(event.dataTransfer.files);
      if (files.length > 0) void onFiles(files);
    },
  };
}

export const unhandledFileDropGuards = {
  onDragOver(event: DragEvent<HTMLElement>) {
    const target = event.target;
    const editable = target && "isContentEditable" in target && target.isContentEditable === true;
    if (!event.defaultPrevented && !editable) allowNativeDrop(event, fileTransferType, "none");
  },
  onDrop(event: DragEvent<HTMLElement>) {
    if (!event.defaultPrevented && event.dataTransfer.types.includes(fileTransferType)) {
      takeNativeDrop(event, fileTransferType);
    }
  },
};
