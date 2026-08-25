import type { AppErrorDto } from "../../lib/ipc/bindings";

type CommandResult<T> =
  | { status: "ok"; data: T }
  | { status: "error"; error: AppErrorDto };

export class QuickDraftCommandError extends Error {
  readonly detail: AppErrorDto;

  constructor(detail: AppErrorDto) {
    super(detail.message);
    this.name = "QuickDraftCommandError";
    this.detail = detail;
  }
}

export async function quickDraftCommandData<T>(promise: Promise<CommandResult<T>>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new QuickDraftCommandError(result.error);
  return result.data;
}

export function quickDraftErrorMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  return "快速草稿操作失败，请稍后重试";
}
