const imageExtensions = new Set([
  "avif",
  "bmp",
  "gif",
  "ico",
  "jpeg",
  "jpg",
  "png",
  "svg",
  "webp",
]);

function normalizedImageFormat(value: string | null): string {
  return (value ?? "")
    .trim()
    .toLowerCase()
    .replace(/^image\//, "")
    .replace(/^x-/, "");
}

export function isRenderableImageUrl(value: string | undefined): value is string {
  if (!value) return false;
  try {
    const url = new URL(value);
    if (url.protocol !== "http:" && url.protocol !== "https:") return false;

    const extension = normalizedImageFormat(url.pathname.match(/\.([^.\/]+)$/)?.[1] ?? null);
    if (imageExtensions.has(extension)) return true;

    return ["format", "fm", "ext", "type"].some((key) =>
      imageExtensions.has(normalizedImageFormat(url.searchParams.get(key))),
    );
  } catch {
    return false;
  }
}
