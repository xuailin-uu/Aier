/** Browser File.type comes from the filename/OS and can disagree with the bytes. */
export function boardImageType(bytes: Uint8Array): string {
  if ([137, 80, 78, 71, 13, 10, 26, 10].every((value, index) => bytes[index] === value)) return "image/png";
  if (bytes[0] === 255 && bytes[1] === 216 && bytes[2] === 255) return "image/jpeg";
  const ascii = (start: number, text: string) => [...text].every((value, index) => bytes[start + index] === value.charCodeAt(0));
  if (ascii(0, "RIFF") && ascii(8, "WEBP")) return "image/webp";
  throw new Error("画板图片只支持实际内容为 PNG、JPEG 或 WebP 的文件");
}

/** Repair MIME metadata only; Rust still validates the complete image and its budget. */
export function normalizeBoardImages<T>(snapshot: T): T {
  const pending: unknown[] = [snapshot];
  while (pending.length) {
    const value = pending.pop();
    if (!value || typeof value !== "object") continue;
    if (Array.isArray(value)) { pending.push(...value); continue; }
    const record = value as Record<string, unknown>;
    if (typeof record.url === "string" && record.url.startsWith("data:image/")) {
      const match = /^data:image\/(?:png|jpeg|webp);base64,(.*)$/s.exec(record.url);
      if (!match) throw new Error("画板图片编码或类型不受支持");
      const data = match[1]!;
      // Twelve bytes identify the supported formats; do not decode the full image twice.
      const prefix = atob(data.slice(0, 16));
      const type = boardImageType(Uint8Array.from(prefix, character => character.charCodeAt(0)));
      record.url = `data:${type};base64,${data}`;
    }
    pending.push(...Object.values(record));
  }
  return snapshot;
}
