import { Folder, FolderOpen, PencilRuler } from "lucide-react";
import { VscodeFileIcon } from "../../components/file-icons";
import type { CloudDocumentMeta } from "../../lib/ipc/bindings";
import { isSpreadsheetName } from "./spreadsheet-formats";

export function documentDisplayName(meta: Pick<CloudDocumentMeta, "name" | "kind">): string {
  if (meta.kind === "folder" || meta.kind === "binary") return meta.name;
  return meta.name.replace(/(?:\.univer(?:-docs|-slides)?\.json|\.drawnix|\.drwanix|\.md)$/i, "") || meta.name;
}
export const documentKindLabels = { folder: "文件夹", markdown: "Markdown", sheet: "表格", document: "文字文档（已停用）", slides: "演示文稿（已停用）", board: "画板", text: "文本文件", binary: "其他文件" };
export const documentTypeLabels = { folder: "文件夹", markdown: "Markdown", sheet: "表格", board: "画板", text: "文本文件", image: "图片", webpage: "HTML 网页", pdf: "PDF", audio: "音频", video: "视频", document: "文字文档（已停用）", slides: "演示文稿（已停用）", other: "其他文件" };
export type CloudFileType = keyof typeof documentTypeLabels;
export function documentFileType(meta: Pick<CloudDocumentMeta, "kind" | "name">): CloudFileType {
  if (["folder", "sheet", "board", "document", "slides"].includes(meta.kind)) return meta.kind as "folder" | "sheet" | "board" | "document" | "slides";
  if (isSpreadsheetName(meta.name)) return "sheet";
  if (meta.kind === "markdown" || /\.md$/i.test(meta.name)) return "markdown";
  if (/\.(png|jpe?g|gif|webp|bmp|svg|ico|avif|tiff?|heic|heif)$/i.test(meta.name)) return "image";
  if (/\.(html?|xhtml)$/i.test(meta.name)) return "webpage";
  if (/\.pdf$/i.test(meta.name)) return "pdf";
  if (/\.(mp3|wav|ogg|oga|flac|m4a|aac)$/i.test(meta.name)) return "audio";
  if (/\.(mp4|webm|ogv|mov|m4v)$/i.test(meta.name)) return "video";
  return /\.txt$/i.test(meta.name) ? "text" : "other";
}
export const isSpreadsheetFile = (meta: Pick<CloudDocumentMeta, "kind" | "name">) => meta.kind !== "folder" && meta.kind !== "sheet" && documentFileType(meta) === "sheet";
export function CloudDocumentIcon({ kind, name, folderColor, expanded = false }: Pick<CloudDocumentMeta, "kind" | "name"> & { expanded?: boolean; folderColor?: CloudDocumentMeta["folderColor"] }) {
  if (kind !== "folder" && kind !== "board") return <VscodeFileIcon name={documentFileType({ kind, name }) === "sheet" ? "workbook.xlsx" : kind === "document" ? "document.docx" : kind === "slides" ? "presentation.pptx" : name} isDirectory={false} size={18} className="cloud-document-icon" />;
  const Icon = kind === "folder" ? (expanded ? FolderOpen : Folder) : PencilRuler;
  return <Icon size={18} className={`cloud-document-icon cloud-document-icon--${kind}`} data-folder-color={kind === "folder" ? folderColor ?? "amber" : undefined} aria-hidden="true" />;
}
export function documentDate(value?: string | null): string {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "—" : date.toLocaleString("zh-CN", { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hour12: false });
}
export function documentSize(bytes: number, precision: 1 | 2 = 1): string {
  return bytes < 1024 ? `${bytes} B` : bytes < 1024 * 1024 ? `${(bytes / 1024).toFixed(precision)} KB` : `${(bytes / (1024 * 1024)).toFixed(precision)} MB`;
}
