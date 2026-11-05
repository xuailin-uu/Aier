import type { CloudDocument } from "../../lib/ipc/bindings";
import type { FileContentPreviewKind } from "../../components/editors";
import { documentFileType } from "./presentation";

const mimeTypes: Record<string, string> = {
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp", bmp: "image/bmp", svg: "image/svg+xml", ico: "image/x-icon", avif: "image/avif", tif: "image/tiff", tiff: "image/tiff", heic: "image/heic", heif: "image/heif",
  pdf: "application/pdf", mp3: "audio/mpeg", wav: "audio/wav", ogg: "audio/ogg", oga: "audio/ogg", flac: "audio/flac", m4a: "audio/mp4", aac: "audio/aac", mp4: "video/mp4", webm: "video/webm", ogv: "video/ogg", mov: "video/quicktime", m4v: "video/mp4",
};
export function cloudFilePreview(document: CloudDocument): { kind: FileContentPreviewKind; text: string; dataUrl: string } | null {
  const kind = documentFileType(document.meta);
  if (kind !== "webpage" && kind !== "image" && kind !== "pdf" && kind !== "audio" && kind !== "video") return null;
  if (kind === "webpage") {
    if (document.meta.kind !== "binary") return { kind, text: document.content, dataUrl: "" };
    const bytes = Uint8Array.from(atob(document.content), character => character.charCodeAt(0));
    const encoding = bytes[0] === 0xff && bytes[1] === 0xfe ? "utf-16le" : bytes[0] === 0xfe && bytes[1] === 0xff ? "utf-16be" : "utf-8";
    return { kind, text: new TextDecoder(encoding).decode(bytes), dataUrl: "" };
  }
  let base64 = document.content;
  if (document.meta.kind !== "binary") {
    const bytes = new TextEncoder().encode(document.content);
    const chunks: string[] = [];
    for (let index = 0; index < bytes.length; index += 8192) chunks.push(String.fromCharCode(...bytes.subarray(index, index + 8192)));
    base64 = btoa(chunks.join(""));
  }
  const extension = document.meta.name.split(".").at(-1)?.toLowerCase() ?? "";
  return { kind, text: "", dataUrl: `data:${mimeTypes[extension] ?? "application/octet-stream"};base64,${base64}` };
}
