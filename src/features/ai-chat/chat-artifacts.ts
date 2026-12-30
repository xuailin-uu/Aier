import { commands, type AgentToolCall, type AiChatMessage, type AiChatMessagePage, type FilePreview } from "../../lib/ipc/bindings";
import { commandData } from "../local-terminal/ipc";
import { buildAgentExecutionLayout, isSubagentCall, latestAgentFileChange } from "./agent-execution-model";
import { messageSources } from "./WebSearchSources";

export const artifactTypes = ["图片", "视频", "压缩包", "文档", "PDF", "其他"] as const;
type Category = typeof artifactTypes[number];
type Source =
  | { kind: "snapshot"; callId: string }
  | { kind: "attachment"; id: string }
  | { kind: "legacy"; callId: string; text: string };
export type ChatArtifact = {
  id: string; name: string; path: string; category: Category; createdAt: string;
  conversationId: string; messageId: string; source: Source;
};

export function artifactCategory(path: string, mime = "", explicit = false): Category | null {
  const lower = path.toLowerCase().replaceAll("\\", "/");
  const name = lower.split("/").at(-1);
  if (!name || /(^|\/)(\.git|node_modules|__pycache__|\.venv|\.idea|\.vscode|\.cache|target\/debug|target\/release)\//.test(lower)
    || /^(\.|makefile$|dockerfile|cmakelists\.txt$|cargo\.lock$|package-lock\.json$|tsconfig\.)/.test(name)
    || !explicit && /\.(js|cjs|mjs|jsx|tsx?|mts|cts|vue|svelte|astro|css|s[ac]ss|less|py[ciw]?|java|class|rs|go|rb|php|swift|kt[sm]?|scala|c|cc|cpp|cxx|h|hpp|cs|fs|vb|m|mm|asm|lua|dart|r|pl|sh|bash|zsh|bat|cmd|ps1|psm1|sql|toml|ini|conf|lock|ya?ml|jsonc?|xml|gradle|csproj|sln|map|wasm|o|obj|dll|exe|so|pdb|lib|a)$/.test(name)) return null;
  if (/\.(png|jpe?g|webp|gif|avif|bmp|svg|ico|tiff?|heic|heif)$/.test(name) || mime.startsWith("image/")) return "图片";
  if (/\.(mp4|m4v|mov|webm|ogv|mkv|avi|wmv|flv|mpeg|mpg|3gp)$/.test(name) || mime.startsWith("video/")) return "视频";
  if (/\.(zip|7z|rar|tar|gz|tgz|bz2|xz|zst|tbz2|txz)$/.test(name)) return "压缩包";
  if (name.endsWith(".pdf") || mime === "application/pdf") return "PDF";
  if (/\.(md|markdown|txt|html?|docx?|xlsx?|pptx?|od[stp]|csv|tsv|rtf|epub|pages|numbers|key|wps)$/.test(name) || mime === "text/plain") return "文档";
  return "其他";
}

function legacyFiles(call: AgentToolCall, add: (path: string, source: Source) => void) {
  if (call.status !== "completed" || !call.output || !["execute", "run_script", "write_file", "edit_file", "mcp__task_bash"].includes(call.name)) return;
  try {
    const result = JSON.parse(call.output) as Record<string, unknown> | null;
    if (result?.exitCode !== 0 || result.error !== null || !Array.isArray(result.artifacts)) return;
    for (const file of result.artifacts) {
      if (file?.role === "deliverable" && typeof file.path === "string" && typeof file.text === "string")
        add(file.path, { kind: "legacy", callId: call.id, text: file.text });
    }
  } catch { /* Plain shell output has no structured deliverables. */ }
}

// Only resolve names against the retained creations from this turn. Never read
// a path supplied by reply text, and never guess between duplicate basenames.
function deliveredFiles(result: string, files: Map<string, Source>, add: (path: string, source: Source, explicit: boolean) => void) {
  const normalize = (text: string) => text.replaceAll("\\", "/").toLowerCase();
  const byName = new Map<string, string[]>();
  for (const path of files.keys()) {
    const name = normalize(path).split("/").at(-1)!;
    const group = byName.get(name) ?? [];
    group.push(path);
    byName.set(name, group);
  }
  const hits = new Map<string, boolean>();
  function resolve(raw: string, explicit = false) {
    raw = raw.replace(/^\/work(?=\/outputs\/)/u, "");
    const parts = normalize(raw).split("/").filter(part => part && part !== ".");
    if (parts.includes("..")) return;
    const group = byName.get(parts.at(-1) ?? "");
    if (!group) return;
    const reference = "/" + parts.join("/");
    // A public output link cannot fall back to a similarly named project file.
    if (reference.startsWith("/outputs/") && raw.startsWith("/")) {
      const exact = group.find(path => path === raw);
      if (exact) hits.set(exact, explicit || !!hits.get(exact));
      return;
    }
    const matches = group.filter(path => {
      const candidate = "/" + normalize(path).replace(/^\/+/u, "");
      return candidate.endsWith(reference) || reference.endsWith(candidate);
    });
    const path = matches.length === 1 ? matches[0] : undefined;
    if (path) hits.set(path, explicit || !!hits.get(path));
  }
  const plain = result.replace(/!?\[[^\]\n]*\]\(([^)\n]+)\)/gu, (_, href: string) => {
    if (!/^(?:https?:|data:)/iu.test(href)) {
      href = href.replace(/^(?:sandbox:|file:\/\/)/iu, "");
      try { resolve(decodeURIComponent(href.split(/[?#]/u)[0] ?? "").replace(/^<|>$/gu, ""), true); }
      catch { resolve(href, true); }
    }
    return " ";
  }).replace(/https?:\/\/\S+/giu, " ");
  for (const match of plain.matchAll(/\x60([^\x60\n]+)\x60/gu)) resolve(match[1]!);
  for (const text of plain.split(/[\s\x60"'<>()[\]，。；：、【】「」,;！!?]+/u)) {
    if (text) resolve(text.replace(/\.$/u, ""));
  }
  for (const [path, source] of files) if (hits.has(path)) add(path, source, !!hits.get(path));
}

export function summaryRecords(messages: readonly AiChatMessage[]) {
  return messages.flatMap(({ id, conversationId, role, status, createdAt, webSearch, toolCalls }) => {
    if (role !== "assistant") return [];
    const sources = webSearch?.status === "completed" && webSearch.results.length
      ? webSearch.results : messageSources({ webSearch, toolCalls });
    const hasSubagent = toolCalls.some(isSubagentCall);
    // A follow-up can belong to another assistant message, including one on an older page.
    const receipts = hasSubagent ? toolCalls : toolCalls.filter(call => call.parentCallId?.startsWith("subagent:"));
    if (!receipts.length && !sources.length) return [];
    return [{
      id, conversationId, status, createdAt,
      toolCalls: receipts,
      sources: sources.map(({ url, title, snippet }) => ({ url, title, snippet })),
    }];
  });
}

export type SummaryRecord = ReturnType<typeof summaryRecords>[number];

export async function artifactPage(conversationId: string, limit: number, beforeSequence: number | null, signal: AbortSignal, latestPage?: AiChatMessagePage) {
  const page = latestPage ?? await commandData(commands.listAiChatMessages({ conversationId, beforeSequence, limit }));
  const items = new Map<string, ChatArtifact>();
  let failed = 0;
  const messages = page.items.filter(item => item.conversationId === conversationId).sort((a, b) => b.sequence - a.sequence);
  for (const message of messages) {
    signal.throwIfAborted();
    if (message.role !== "assistant" || message.status !== "completed") continue;
    const add = (path: string, source: Source, explicit: boolean, mime?: string) => {
      const category = artifactCategory(path, mime, explicit);
      if (!category) return;
      const key = source.kind === "attachment" ? source.id : path;
      const id = JSON.stringify([conversationId, message.id, source.kind, key]);
      const name = path.split(/[\\/]/).at(-1) ?? path;
      items.set(id, { id, path, name, category, source, conversationId, messageId: message.id, createdAt: message.createdAt });
    };
    for (const file of message.attachments) add(file.fileName, { kind: "attachment", id: file.id }, true, file.mediaType);
    const { result } = buildAgentExecutionLayout(message.toolCalls, message.content, message.status);
    if (!result.trim()) continue;
    const candidates = new Map<string, Source>();
    const change = latestAgentFileChange(message.toolCalls);
    if (!change) {
      for (const call of message.toolCalls) legacyFiles(call, (path, source) => candidates.set(path, source));
    }
    if (change) {
      try {
        const snapshot = await commandData(commands.readAiAgentArtifacts(conversationId, message.id, change.callId));
        for (const path of [...snapshot.images, ...snapshot.files]) candidates.set(path, { kind: "snapshot", callId: change.callId });
      } catch { failed++; }
    }
    deliveredFiles(result, candidates, add);
  }
  return { items: [...items.values()], records: summaryRecords(messages), failed, next: page.hasMore ? page.nextBeforeSequence : null };
}

export async function artifactPreview({ conversationId, messageId, path, source }: ChatArtifact): Promise<FilePreview | null> {
  if (source.kind === "snapshot") return commandData(commands.readAiAgentDiffPreview(conversationId, messageId, source.callId, path));
  if (source.kind === "legacy") return { kind: "text", text: source.text, dataUrl: null, mimeType: "text/plain", truncated: false };
  const file = await commandData(commands.readAiChatAttachment({ attachmentId: source.id }));
  if (!file.dataBase64) return null;
  const mimeType = file.mediaType;
  const kind = mimeType.startsWith("image/") ? "image" : mimeType.startsWith("video/") ? "video"
    : mimeType === "application/pdf" ? "pdf" : "unsupported";
  return { kind, mimeType, dataUrl: "data:" + mimeType + ";base64," + file.dataBase64, truncated: false, text: null };
}

export async function downloadArtifact(item: ChatArtifact) {
  const { conversationId, messageId, path, source } = item;
  return commandData(commands.saveAiChatArtifact(conversationId, messageId,
    source.kind === "attachment" ? null : source.callId, source.kind === "attachment" ? source.id : path));
}
