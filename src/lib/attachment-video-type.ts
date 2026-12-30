const types = new Map([
  ["mp4", "video/mp4"], ["m4v", "video/mp4"], ["mov", "video/quicktime"],
  ["webm", "video/webm"], ["mkv", "video/x-matroska"], ["avi", "video/x-msvideo"],
  ["ogv", "video/ogg"],
]);

export const videoExtensions = Array.from(types.keys(), ext => "." + ext);

export function attachmentVideoType(name: string) {
  const dot = name.lastIndexOf(".");
  return dot < 0 ? undefined : types.get(name.slice(dot + 1).toLowerCase());
}
