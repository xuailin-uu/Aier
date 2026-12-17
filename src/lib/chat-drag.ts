import type { DragEvent } from "react";
import { allowNativeDrop, externalFileDropHandlers, finishNativeDrag, leaveNativeDrop, previewNativeDrag, takeNativeDrop } from "./native-drag";

const type = "application/x-toolbox-chat-drag";
export type DroppedFiles = File[] | (() => Promise<File>);
type Payload = { text: string } | { load: () => Promise<File> };
const drags = new WeakMap<Document, { id: string; payload: Payload }>();

// Keep paths, file bytes and message contents inside the current WebView.
// A transfer from another window cannot manufacture a file read.
export function beginChatDrag(event: DragEvent<HTMLElement>, label: string, payload: Payload) {
  const id = crypto.randomUUID();
  event.dataTransfer.clearData();
  event.dataTransfer.effectAllowed = "copy";
  event.dataTransfer.setData(type, id);
  drags.set(event.currentTarget.ownerDocument, { id, payload });
  previewNativeDrag(event, label);
  event.stopPropagation();
}

export function endChatDrag(event: DragEvent<HTMLElement>) {
  drags.delete(event.currentTarget.ownerDocument);
  finishNativeDrag(event);
}

export function fileDrag(label: string, load: () => Promise<File>) {
  return {
    draggable: true,
    onDragStartCapture: (event: DragEvent<HTMLElement>) => beginChatDrag(event, label, { load }),
    onDragEndCapture: endChatDrag,
  };
}

export function composerDropHandlers(
  files: (input: DroppedFiles) => Promise<void>,
  text: (value: string) => void,
  enabled: boolean,
) {
  const external = externalFileDropHandlers(files, enabled);
  return {
    onDragLeave: leaveNativeDrop,
    onDragOver(event: DragEvent<HTMLElement>) {
      const valid = enabled && drags.has(event.currentTarget.ownerDocument);
      if (!allowNativeDrop(event, type, valid ? "copy" : "none")) external.onDragOver(event);
    },
    onDrop(event: DragEvent<HTMLElement>) {
      if (!takeNativeDrop(event, type)) return external.onDrop(event);
      event.stopPropagation();
      const doc = event.currentTarget.ownerDocument;
      const active = drags.get(doc);
      drags.delete(doc);
      if (!enabled || !active || active.id !== event.dataTransfer.getData(type)) return;
      if ("text" in active.payload) text(active.payload.text);
      else void files(active.payload.load);
    },
  };
}

const extensions: Record<string, string> = {
  javascript: "js", typescript: "ts", python: "py", rust: "rs", ruby: "rb", golang: "go",
  kotlin: "kt", csharp: "cs", "c#": "cs", "c++": "cpp", shell: "sh", bash: "sh",
  powershell: "ps1", markdown: "md", plaintext: "txt", text: "txt", yaml: "yml",
};

export function codeDrag(language: string, code: string) {
  const suffix = Object.hasOwn(extensions, language) ? extensions[language] : language;
  const name = "code." + (suffix && /^[a-z0-9]+$/iu.test(suffix) ? suffix : "txt");
  return fileDrag(name, async () => new File([code], name, { type: "text/plain" }));
}
