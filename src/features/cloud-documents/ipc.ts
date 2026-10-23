import type { AppErrorDto } from "../../lib/ipc/bindings";

export class CloudDocumentError extends Error {
  constructor(readonly detail: AppErrorDto) { super(detail.message); }
}

export async function cloudData<T>(promise: Promise<{ status: "ok"; data: T } | { status: "error"; error: AppErrorDto }>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new CloudDocumentError(result.error);
  return result.data;
}

export function cloudErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : "云文档操作失败，请重试";
}
