import type { CloudDocumentMeta } from "../../lib/ipc/bindings";
import type { SnapshotEditorHandle } from "./snapshot-editor";
import { convertSpreadsheet } from "./spreadsheet-transfer";

export function isCsvDocument(meta?: Pick<CloudDocumentMeta, "kind" | "name">): boolean {
  return Boolean(meta && (meta.kind === "text" || meta.kind === "binary") && /\.csv$/i.test(meta.name));
}

/** CSV stays a CSV revision; Univer snapshots exist only for the active editor. */
export class CsvDocumentSession {
  private buffer: string;
  private pendingSnapshot: string | null = null;
  private pending: Promise<string> | null = null;
  private encoding: "utf8" | "utf8Bom" | "utf16le" | "utf16be" = "utf8";

  constructor(private readonly initial: string, private readonly name: string, private readonly binary: boolean, private readonly convert = convertSpreadsheet) {
    this.buffer = initial;
  }

  async load(signal: AbortSignal): Promise<string> {
    let bytes = this.binary ? Uint8Array.from(atob(this.initial), character => character.charCodeAt(0)) : new TextEncoder().encode(this.initial);
    if (bytes[0] === 0xff && bytes[1] === 0xfe) this.encoding = "utf16le";
    else if (bytes[0] === 0xfe && bytes[1] === 0xff) this.encoding = "utf16be";
    else if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) this.encoding = "utf8Bom";
    if (!bytes.length) bytes = new TextEncoder().encode("\r\n");
    const result = await this.convert({ type: "import", name: this.name, bytes }, signal);
    if (result.type !== "import") throw new Error("CSV 解析结果无效");
    return result.content;
  }

  hasPendingChanges(editor: SnapshotEditorHandle | null): boolean {
    return this.pendingSnapshot !== null || this.pending !== null || (editor?.hasPendingChanges() ?? false);
  }

  flush(editor: SnapshotEditorHandle | null, signal: AbortSignal, commitEditing = true): Promise<string> {
    if (this.pending) return this.pending;
    this.pending = Promise.resolve().then(async () => {
      if (editor?.hasPendingChanges()) this.pendingSnapshot = await editor.flush(commitEditing);
      // Opening/closing an unchanged CSV must not normalize its original bytes.
      if (this.pendingSnapshot === null) return this.buffer;
      const snapshot = this.pendingSnapshot;
      const workbook = JSON.parse(snapshot) as { sheetOrder?: string[] };
      if (workbook.sheetOrder?.length !== 1) throw new Error("CSV 只能保存一张工作表，请保留一张工作表后重试");
      const result = await this.convert({ type: "export", content: snapshot, format: "csv" }, signal);
      if (result.type !== "export") throw new Error("CSV 保存结果无效");
      const text = new TextDecoder("utf-8", { fatal: true }).decode(result.bytes);
      if (!this.binary) {
        if (new TextEncoder().encode(text).length > 2 * 1024 * 1024) throw new Error("CSV 文本超过 2 MiB，请缩小表格后重试保存");
        this.buffer = text;
      } else {
        const bytes = this.encode(text);
        if (bytes.length > 10 * 1024 * 1024) throw new Error("CSV 文件超过 10 MiB，请缩小表格后重试保存");
        // Avoid spreading a multi-megabyte buffer onto the JavaScript call stack.
        const chunks: string[] = [];
        for (let index = 0; index < bytes.length; index += 8192) chunks.push(String.fromCharCode(...bytes.subarray(index, index + 8192)));
        this.buffer = btoa(chunks.join(""));
      }
      this.pendingSnapshot = null;
      return this.buffer;
    }).finally(() => { this.pending = null; });
    return this.pending;
  }

  private encode(text: string): Uint8Array {
    if (this.encoding === "utf16le" || this.encoding === "utf16be") {
      const bytes = new Uint8Array(2 + text.length * 2);
      const littleEndian = this.encoding === "utf16le";
      const view = new DataView(bytes.buffer);
      view.setUint16(0, 0xfeff, littleEndian);
      for (let index = 0; index < text.length; index++) view.setUint16(2 + index * 2, text.charCodeAt(index), littleEndian);
      return bytes;
    }
    return new TextEncoder().encode(this.encoding === "utf8Bom" ? `\uFEFF${text}` : text);
  }
}
