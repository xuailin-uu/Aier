import type { AppErrorDto } from "../../lib/ipc/bindings";

type CommandResult<T> =
  | { status: "ok"; data: T }
  | { status: "error"; error: AppErrorDto };

export class FileManagerCommandError extends Error {
  readonly detail: AppErrorDto;

  constructor(detail: AppErrorDto) {
    super(detail.message);
    this.name = "FileManagerCommandError";
    this.detail = detail;
  }
}

export async function fileCommandData<T>(promise: Promise<CommandResult<T>>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new FileManagerCommandError(result.error);
  return result.data;
}

export function fileErrorMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  return "文件操作失败，请稍后重试";
}
