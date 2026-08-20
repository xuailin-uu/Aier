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

const supportedReportedMediaTypes = new Set([
  "image/png",
  "image/jpeg",
  "image/webp",
  "image/gif",
  "text/plain",
  "text/markdown",
  "text/javascript",
  "text/css",
  "application/json",
  "application/typescript",
  "application/javascript",
  "application/yaml",
]);

export function inferAttachmentMediaType(fileName: string, reportedMediaType: string): string {
  const normalizedReported = reportedMediaType.trim().toLocaleLowerCase();
  if (supportedReportedMediaTypes.has(normalizedReported)) return normalizedReported;

  const extension = fileName.split(".").at(-1)?.toLocaleLowerCase();
  if (extension && extension !== fileName.toLocaleLowerCase()) {
    const inferred = mediaTypeByExtension[extension];
    if (inferred) return inferred;
  }

  return normalizedReported || "application/octet-stream";
}
