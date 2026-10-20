import type { AppErrorDto } from "../../lib/ipc/bindings";

export async function databaseData<T>(promise: Promise<{ status: "ok"; data: T } | { status: "error"; error: AppErrorDto }>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw result.error;
  return result.data;
}

export function databaseError(error: unknown): string {
  if (typeof error === "object" && error !== null && "message" in error && typeof error.message === "string") return error.message;
  return "数据库操作失败，请稍后重试";
}
