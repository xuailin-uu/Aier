import { commands, type AppErrorDto, type CollectionDefinition, type CollectionNode } from "../../lib/ipc/bindings";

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

export const collectionKeys = {
  all: ["api-collections"] as const,
  page: (parentId: string | null, offset: number) => ["api-collections", "nodes", parentId, offset] as const,
};

export function listCollectionPage(parentId: string | null, offset: number) {
  return collectionData(commands.listApiCollectionNodes({ parentId, offset, limit: 50 }));
}

export type CollectionEditorTab = { saved: CollectionDefinition; draft: CollectionDefinition };
export function isCollectionDirty(tab: CollectionEditorTab) {
  return tab.draft.node.name !== tab.saved.node.name || tab.draft.method !== tab.saved.method || tab.draft.url !== tab.saved.url;
}
export function collectionNodeLabel(node: CollectionNode) {
  return node.kind === "collection" ? "集合配置" : node.kind === "folder" ? "文件夹配置" : node.kind === "websocket" ? "WebSocket" : node.method ?? "GET";
}
