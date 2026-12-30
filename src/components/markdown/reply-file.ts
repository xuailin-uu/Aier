// Preserve local Markdown destinations through sanitization as inert fragments.
// The desktop host independently resolves the path inside the conversation scope.
const fragment = "#toolbox-reply-file=";
export function replyFilePath(raw: string, inline = false): string | null {
  if (!raw || raw.length > 4096 || /[\u0000-\u001f\u007f\ud800-\udfff]/u.test(raw)) return null;
  let value = raw.trim();
  if (!inline) {
    value = value.split(/[?#]/u, 1)[0] ?? "";
    try { value = decodeURIComponent(value); } catch { return null; }
    value = value.replace(/^file:\/\/\/(?=[a-z]:[\\/])/iu, "").replace(/^file:\/\/(?=\/)/iu, "");
  }
  value = value.replace(/\\/gu, "/").replace(/:\d+(?::\d+)?$/u, "");
  value = value.replace(/^(?:sandbox:)?(?:\/work)?(?=\/outputs\/)/u, "");
  if (!value || value.startsWith("//") && !/^\/\/wsl(?:\$|\.localhost)\//iu.test(value)
    || /[:<>"|?*\u0000-\u001f]/u.test(value.replace(/^[a-z]:\//iu, ""))
    || value.split("/").includes("..")) return null;
  if (inline && !/^(?:[^\s/]*\/)*[^\s/]+\.(?:mdx?|tsx?|jsx?|mjs|cjs|json|py|rs|go|java|kt|swift|cpp|c|h|hpp|cs|vue|svelte|toml|yaml|yml|ini|sql|sh|ps1|css|scss|html?|xml|log|txt|csv|tsv|xlsx?|xlsm|xlsb|ods|docx|docm|dotx|pptx|pptm|ppsx|odt|odp|pdf|png|jpe?g|gif|webp|svg|avif|ico|bmp|aac|opus|ogv|mp3|wav|ogg|oga|m4a|flac|mp4|m4v|webm|mov|jsonc|jsonl|markdown)$/iu.test(value)) return null;
  return /(?:^|\/)[^/]+\.[a-z0-9_-]{1,16}$/iu.test(value) ? value : null;
}

export function replyFileFragment(href: string): string | null {
  const path = replyFilePath(href);
  return path ? fragment + encodeURIComponent(path) : null;
}

export function readReplyFileFragment(href: string): string | null {
  if (!href.startsWith(fragment)) return null;
  return replyFilePath(href.slice(fragment.length));
}
