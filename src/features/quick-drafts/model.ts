import type {
  QuickDraft,
  QuickDraftEncoding,
  QuickDraftLineEnding,
} from "../../lib/ipc/bindings";

export function quickDraftExtension(name: string): string {
  const index = name.lastIndexOf(".");
  if (index <= 0 || index === name.length - 1) return "TXT";
  return name.slice(index + 1).toUpperCase();
}

export function quickDraftNameStem(name: string): string {
  const index = name.lastIndexOf(".");
  return index > 0 ? name.slice(0, index) : name;
}

export function isMarkdownDraft(name: string): boolean {
  return /\.md$/i.test(name);
}

export function quickDraftEncodingLabel(encoding: QuickDraftEncoding): string {
  switch (encoding) {
    case "utf8": return "UTF-8";
    case "utf8Bom": return "UTF-8 BOM";
    case "utf16Le": return "UTF-16 LE";
    case "utf16Be": return "UTF-16 BE";
  }
}

export function quickDraftLineEndingLabel(lineEnding: QuickDraftLineEnding): string {
  switch (lineEnding) {
    case "crLf": return "Windows (CRLF)";
    case "lf": return "Unix (LF)";
    case "mixed": return "混合换行";
    case "none": return "无换行";
  }
}

export function quickDraftFileStateLabel(draft: QuickDraft): string {
  switch (draft.fileState) {
    case "unbound": return "未绑定文件";
    case "dirty": return "文件待保存";
    case "saved": return "已保存到文件";
  }
}

export function quickDraftLineEnding(content: string): QuickDraftLineEnding {
  const crlf = (content.match(/\r\n/g) ?? []).length;
  const lf = (content.match(/(^|[^\r])\n/g) ?? []).length;
  if (crlf === 0 && lf === 0) return "none";
  if (crlf === 0) return "lf";
  if (lf === 0) return "crLf";
  return "mixed";
}

export function quickDraftSearch(drafts: QuickDraft[], query: string): QuickDraft[] {
  const normalized = query.trim().toLocaleLowerCase();
  if (!normalized) return drafts;
  return drafts.filter((draft) => (
    draft.name.toLocaleLowerCase().includes(normalized)
    || draft.filePath?.toLocaleLowerCase().includes(normalized)
  ));
}
