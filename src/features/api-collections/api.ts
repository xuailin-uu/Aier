import { commands, type AppErrorDto, type CollectionConfiguration, type CollectionDefinition, type CollectionNavigationResult, type CollectionNode, type CollectionNodePath } from "../../lib/ipc/bindings";

export async function collectionData<T>(promise: Promise<{ status: "ok"; data: T } | { status: "error"; error: AppErrorDto }>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw result.error;
  return result.data;
}

export function collectionError(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (error && typeof error === "object" && "message" in error && typeof error.message === "string") return error.message;
  return "集合操作失败，请保留修改后重试";
}

// The host bounds a single path lookup to 32 IDs. Refresh every batch in order.
export async function getCollectionTabPaths(ids: string[]) {
  const batchSize = 32;
  const paths: CollectionNodePath[] = [];
  for (let start = 0; start < ids.length; start += batchSize) {
    paths.push(...await collectionData(commands.getApiCollectionPaths(ids.slice(start, start + batchSize))));
  }
  return paths;
}

export const collectionKeys = {
  all: ["api-collections"] as const,
  page: (parentId: string | null, offset: number) => ["api-collections", "nodes", parentId, offset] as const,
};

// Expanding/refreshing 32 folders must not burst past the backend's eight-operation budget.
let reads = 0;
const waiting: Array<{ run: () => void; cancel: () => void }> = [];
export async function listCollectionPage(parentId: string | null, offset: number, signal?: AbortSignal) {
  await new Promise<void>((resolve, reject) => {
    if (signal?.aborted) { reject(new DOMException("读取已取消", "AbortError")); return; }
    const cancel = () => { const index = waiting.indexOf(entry); if (index >= 0) waiting.splice(index, 1); reject(new DOMException("读取已取消", "AbortError")); };
    const entry = { run: () => { signal?.removeEventListener("abort", cancel); reads += 1; resolve(); }, cancel };
    if (reads < 4) entry.run();
    else if (waiting.length >= 33) reject(new Error("目录读取已达上限，请稍后重试"));
    else { waiting.push(entry); signal?.addEventListener("abort", cancel, { once: true }); }
  });
  try { return await collectionData(commands.listApiCollectionNodes({ parentId, offset, limit: 50 })); }
  finally { reads -= 1; waiting.shift()?.run(); }
}

export type CollectionPanelSection = "message" | "parameters" | "headers" | "script" | "authorization" | "body" | "settings";
export type CollectionEditorTab = { saved: CollectionDefinition; draft: CollectionDefinition; section?: CollectionPanelSection };
const signatures = new WeakMap<CollectionConfiguration, string>();
function configurationSignature(value: CollectionConfiguration) { let signature = signatures.get(value); if (signature === undefined) { signature = JSON.stringify(value); signatures.set(value, signature); } return signature; }
const weights = new WeakMap<CollectionDefinition, number>();
function definitionBytes(value: CollectionDefinition) { let bytes = weights.get(value); if (bytes === undefined) { bytes = new TextEncoder().encode(JSON.stringify(value)).length; weights.set(value, bytes); } return bytes; }
export function collectionDraftsFit(tabs: CollectionEditorTab[]) { return tabs.reduce((sum, tab) => sum + definitionBytes(tab.saved) + definitionBytes(tab.draft), 0) <= 16 * 1024 * 1024; }
export function collectionSensitiveKey(value: string) { const key = value.toLowerCase().replace(/[-_]/g, ""); return ["authorization", "proxyauthorization", "cookie", "setcookie", "password", "passwd", "secret", "token", "apikey", "clientsecret", "accesstoken", "refreshtoken", "xapikey"].some(part => key === part || key.endsWith(part)); }
export function isCollectionDirty(tab: CollectionEditorTab) {
  return tab.draft.node.name !== tab.saved.node.name || tab.draft.method !== tab.saved.method || tab.draft.url !== tab.saved.url || configurationSignature(tab.draft.configuration) !== configurationSignature(tab.saved.configuration) || JSON.stringify(tab.draft.http) !== JSON.stringify(tab.saved.http) || JSON.stringify(tab.draft.websocket) !== JSON.stringify(tab.saved.websocket);
}
export function collectionNodeLabel(node: CollectionNode) {
  return node.kind === "collection" ? "集合配置" : node.kind === "folder" ? "文件夹配置" : node.kind === "websocket" ? "WebSocket" : node.method ?? "GET";
}

export function refreshCollectionTabs(tabs: CollectionEditorTab[], paths: CollectionNodePath[], result?: CollectionNavigationResult): CollectionEditorTab[] {
  const byId = new Map(paths.map(path => [path.node.id, path]));
  return tabs.filter(tab => !result?.deletedTabs.includes(tab.saved.node.id)).map(tab => {
    const path = byId.get(tab.saved.node.id);
    if (!path) return tab;
    // Only our metadata mutation can advance an editor baseline. A concurrent definition save
    // must still produce a revision conflict rather than silently overwriting its body/config.
    const ownChange = result?.node?.id === tab.saved.node.id && tab.saved.node.revision === result.previousRevision;
    const savedNode = ownChange ? path.node : { ...path.node, revision: tab.saved.node.revision, name: tab.saved.node.name };
    const draftName = ownChange && tab.draft.node.name === tab.saved.node.name ? path.node.name : tab.draft.node.name;
    return { ...tab, saved: { ...tab.saved, node: savedNode, ancestors: path.ancestors }, draft: { ...tab.draft, node: { ...savedNode, name: draftName }, ancestors: path.ancestors } };
  });
}
