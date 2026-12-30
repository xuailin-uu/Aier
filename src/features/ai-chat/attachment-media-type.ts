import { attachmentVideoType, videoExtensions } from "../../lib/attachment-video-type";
import type { AiApiFormat, AiChatAttachmentKind } from "../../lib/ipc/bindings";
import catalog from "./attachment-types.json";

export type AttachmentMediaKind = AiChatAttachmentKind;
const extensions = new Map<string, string>();
const kinds = new Map<string, AttachmentMediaKind>();
for (const kind of ["image", "text", "file"] as const) {
  for (const [mime, suffixes] of Object.entries(catalog[kind])) {
    kinds.set(mime, kind);
    for (const suffix of suffixes.split(" ").filter(Boolean)) extensions.set(suffix, mime);
  }
}

function allowed(mime: string, format?: AiApiFormat) {
  return ["application/x-toolbox-binary", "application/zip", "application/gzip", "application/x-tar"].includes(mime) || kinds.get(mime) !== "file" || !format || format === "responses"
    || (format === "chatCompletions" && mime === "application/pdf");
}

function accept(predicate: (mime: string) => boolean) {
  return [...Array.from(kinds.keys()).filter(predicate),
    ...Array.from(extensions).filter(([, mime]) => predicate(mime)).map(([ext]) => "." + ext)].join(",");
}

export const IMAGE_ATTACHMENT_INPUT_ACCEPT = accept(mime => kinds.get(mime) === "image");
export const EDIT_ATTACHMENT_INPUT_ACCEPT = accept(mime => kinds.get(mime) === "image" && mime !== "image/gif");
export const CHAT_ATTACHMENT_INPUT_ACCEPT = accept(() => true);
export function chatAttachmentAccept(format?: AiApiFormat) {
  return format ? accept(mime => allowed(mime, format)) : CHAT_ATTACHMENT_INPUT_ACCEPT;
}

export function agentAttachmentAccept(format?: AiApiFormat) {
  return [chatAttachmentAccept(format), ...videoExtensions].join(",");
}

export function inferAttachmentMediaType(fileName: string, reportedMediaType: string): string {
  const reported = reportedMediaType.split(";")[0]?.trim().toLowerCase() ?? "";
  if (attachmentVideoType(fileName)) return "application/x-toolbox-binary";
  if (/(?:^|__)(?:dockerfile|makefile|jenkinsfile|procfile|gemfile|rakefile|cmakelists\.txt)$/i.test(fileName)) return "text/plain";
  const inferred = fileName.includes(".") ? extensions.get(fileName.split(".").at(-1)?.toLowerCase() ?? "") : undefined;
  if (inferred && (kinds.get(inferred) === "file" || reported === "application/x-yaml")) return inferred;
  return kinds.has(reported) ? reported : inferred ?? (reported || "application/octet-stream");
}

export function attachmentMediaKind(fileName: string, reportedMediaType: string) {
  return kinds.get(inferAttachmentMediaType(fileName, reportedMediaType)) ?? null;
}

const mb = 1024 * 1024;
export type InputFile = { fileName: string; mediaType: string; byteSize: number };
export const inputFile = (file: Pick<File, "name" | "type" | "size">): InputFile => ({
  fileName: file.name, mediaType: inferAttachmentMediaType(file.name, file.type), byteSize: file.size,
});

// Native files and vision inputs have separate budgets. Count Base64 on the wire for vision.
export function attachmentUsage(files: InputFile[], edit = false, format?: AiApiFormat, vision = true) {
  let images = 0, fileBytes = 0, payload = 0;
  const imageLimit = edit ? 16 : 1500;
  let warning = "";
  for (const { fileName, mediaType, byteSize } of files) {
    const kind = kinds.get(mediaType);
    if (!kind) warning = "不支持该附件格式，" + fileName;
    else if (edit && (kind !== "image" || mediaType === "image/gif")) warning = "图片编辑仅支持 PNG、JPEG 或 WebP 图片。";
    else if (!allowed(mediaType, format)) warning = fileName + " 无法通过当前接口发送，请使用 Responses 接口。";
    else if (!edit && !vision && (kind === "image" || mediaType === "application/pdf")) warning = "图片和 PDF 需要支持视觉输入的模型，请更换模型或移除附件。";
    else if ((edit || kind !== "image") && byteSize >= 50 * mb) warning = fileName + " 必须小于 50 MB。";
    else if (kind === "image") images++;
    else fileBytes += byteSize;
    payload += Math.ceil(byteSize / 3) * 4 + mediaType.length + 13;
    if (warning) break;
  }
  if (!warning && images > imageLimit) warning = "一次最多提交 " + imageLimit + " 张图片。";
  if (!warning && fileBytes > 50 * mb) warning = "单次请求的文件总大小不能超过 50 MB。";
  if (!warning && !edit && images && payload > 512 * mb) warning = "图片及文件编码后请求不能超过 512 MB。";
  const near = images >= imageLimit * 0.8 || fileBytes >= 40 * mb || (!edit && payload >= 512 * mb * 0.8);
  const label = [images ? "图片 " + images + " / " + imageLimit : "",
    fileBytes ? "文件 " + (fileBytes / mb).toFixed(1) + " / 50 MB" : "",
    images && !edit ? "预计附件载荷 " + (payload / mb).toFixed(1) + " / 512 MB" : ""].filter(Boolean).join(" · ");
  return { warning, label, near };
}

function namedClipboardFile(file: File, index: number, timestamp: number): File {
  if (file.name.trim()) return file;
  const mediaType = inferAttachmentMediaType(file.name, file.type);
  const extension = Array.from(extensions).find(([, mime]) => mime === mediaType)?.[0];
  const suffix = index === 0 ? "" : `-${index + 1}`;
  return new File([file], `clipboard-${timestamp}${suffix}${extension ? "." + extension : ""}`, {
    type: mediaType,
    lastModified: file.lastModified || timestamp,
  });
}

export function pastedAttachmentFiles(
  clipboardData: Pick<DataTransfer, "files" | "items">,
  timestamp = Date.now(),
): File[] {
  const files = Array.from(clipboardData.files);
  const candidates = files.length ? files : Array.from(clipboardData.items)
    .filter((item) => item.kind === "file")
    .map((item) => item.getAsFile())
    .filter((file): file is File => file !== null);

  // Let the same per-file checks as the picker report unsupported files and model limits.
  return candidates.map((file, index) => namedClipboardFile(file, index, timestamp));
}
