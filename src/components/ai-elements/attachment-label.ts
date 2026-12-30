export function attachmentName(filename: string) {
  const characters = Array.from(filename);
  if (characters.length <= 22) return filename;
  const dot = filename.lastIndexOf(".");
  const extension = dot > 0 ? Array.from(filename.slice(dot)).length : 0;
  const tail = Math.min(14, Math.max(7, extension + 2));
  return characters.slice(0, 21 - tail).join("") + "…" + characters.slice(-tail).join("");
}

export function attachmentSize(bytes: number) {
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  let index = 0;
  while (bytes >= 1024 && index < units.length - 1) {
    bytes /= 1024;
    index++;
  }
  return `${Number(bytes.toFixed(1))} ${units[index]}`;
}
