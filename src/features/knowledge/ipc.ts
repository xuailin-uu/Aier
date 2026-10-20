import type { AppErrorDto } from "../../lib/ipc/bindings";

export async function commandData<T>(promise: Promise<
  { status: "ok"; data: T } | { status: "error"; error: AppErrorDto }
>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new Error(result.error.message);
  return result.data;
}

export function knowledgeErrorMessage(error: unknown) {
  const message = error instanceof Error ? error.message : typeof error === "string" ? error : "知识库操作失败，请稍后重试";
  if (/not allowed|not found|unknown command/i.test(message)) return "文档服务尚未就绪，请重新启动应用后重试";
  return message;
}
