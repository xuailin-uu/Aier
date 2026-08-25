import type { AppErrorDto } from "../../lib/ipc/bindings";

type CommandResult<T> =
  | { status: "ok"; data: T }
  | { status: "error"; error: AppErrorDto };

export class EnvironmentCommandError extends Error {
  readonly detail: AppErrorDto;

  constructor(detail: AppErrorDto) {
    super(detail.message);
    this.name = "EnvironmentCommandError";
    this.detail = detail;
  }
}

export async function environmentCommandData<T>(promise: Promise<CommandResult<T>>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new EnvironmentCommandError(result.error);
  return result.data;
}

export function environmentErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : "环境变量操作失败，请稍后重试";
}
