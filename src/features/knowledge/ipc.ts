import type { AppErrorDto } from "../../lib/ipc/bindings";

export async function commandData<T>(promise: Promise<
  { status: "ok"; data: T } | { status: "error"; error: AppErrorDto }
>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new Error(result.error.message);
  return result.data;
}

export function knowledgeErrorMessage(error: unknown) {
  return error instanceof Error ? error.message : "知识库操作失败，请稍后重试";
}
