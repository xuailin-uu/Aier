const mediaTypeByExtension: Readonly<Record<string, string>> = {
  css: "text/css",
  gif: "image/gif",
  go: "text/plain",
  java: "text/plain",
  jpeg: "image/jpeg",
  jpg: "image/jpeg",
  js: "application/javascript",
  json: "application/json",
  jsx: "application/javascript",
  md: "text/markdown",
  png: "image/png",
  py: "text/plain",
  rs: "text/plain",
  ts: "application/typescript",
  tsx: "application/typescript",
  txt: "text/plain",
  webp: "image/webp",
  yaml: "application/yaml",
  yml: "application/yaml",
};

const supportedImageMediaTypes = new Set([
  "image/png",
  "image/jpeg",
  "image/webp",
  "image/gif",
]);

const supportedTextMediaTypes = new Set([
  "text/plain",
  "text/markdown",
  "text/javascript",
  "text/css",
  "application/json",
  "application/typescript",
  "application/javascript",
  "application/yaml",
]);

const supportedReportedMediaTypes = new Set([
  ...supportedImageMediaTypes,
  ...supportedTextMediaTypes,
]);

const imageExtensionByMediaType: Readonly<Record<string, string>> = {
  "image/gif": "gif",
  "image/jpeg": "jpg",
  "image/png": "png",
  "image/webp": "webp",
};

export type AttachmentMediaKind = "image" | "text";

const supportedExtensions = Object.keys(mediaTypeByExtension);
const supportedImageExtensions = supportedExtensions.filter((extension) =>
  supportedImageMediaTypes.has(mediaTypeByExtension[extension] ?? ""),
);

export const IMAGE_ATTACHMENT_INPUT_ACCEPT = [
  ...supportedImageMediaTypes,
  ...supportedImageExtensions.map((extension) => `.${extension}`),
].join(",");

export const CHAT_ATTACHMENT_INPUT_ACCEPT = [
  ...supportedImageMediaTypes,
  ...supportedTextMediaTypes,
  ...supportedExtensions.map((extension) => `.${extension}`),
].join(",");

export function inferAttachmentMediaType(fileName: string, reportedMediaType: string): string {
  const normalizedReported = reportedMediaType.trim().toLowerCase();
  if (supportedReportedMediaTypes.has(normalizedReported)) return normalizedReported;

  const extension = fileName.split(".").at(-1)?.toLowerCase();
  if (extension && extension !== fileName.toLowerCase()) {
    const inferred = mediaTypeByExtension[extension];
    if (inferred) return inferred;
  }

  return normalizedReported || "application/octet-stream";
}

export function attachmentMediaKind(
  fileName: string,
  reportedMediaType: string,
): AttachmentMediaKind | null {
  const mediaType = inferAttachmentMediaType(fileName, reportedMediaType);
  if (supportedImageMediaTypes.has(mediaType)) return "image";
  if (supportedTextMediaTypes.has(mediaType)) return "text";
  return null;
}

function namedClipboardImage(file: File, index: number, timestamp: number): File {
  if (file.name.trim()) return file;
  const mediaType = inferAttachmentMediaType(file.name, file.type);
  const extension = imageExtensionByMediaType[mediaType] ?? "png";
  const suffix = index === 0 ? "" : `-${index + 1}`;
  return new File([file], `clipboard-${timestamp}${suffix}.${extension}`, {
    type: mediaType,
    lastModified: file.lastModified || timestamp,
  });
}

export function pastedImageFiles(
  clipboardData: Pick<DataTransfer, "files" | "items">,
  timestamp = Date.now(),
): File[] {
  const itemFiles = Array.from(clipboardData.items)
    .filter((item) => item.kind === "file")
    .map((item) => item.getAsFile())
    .filter((file): file is File => file !== null);
  const candidates = itemFiles.length > 0 ? itemFiles : Array.from(clipboardData.files);

  return candidates
    .filter((file) => attachmentMediaKind(file.name, file.type) === "image")
    .map((file, index) => namedClipboardImage(file, index, timestamp));
}
