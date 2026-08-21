import type { AppErrorDto } from "../../lib/ipc/bindings";

export type CommandResult<T> =
  | { status: "ok"; data: T }
  | { status: "error"; error: AppErrorDto };

export class PortProcessCommandError extends Error {
  readonly detail: AppErrorDto;

  constructor(detail: AppErrorDto) {
    super(detail.message);
    this.name = "PortProcessCommandError";
    this.detail = detail;
  }
}

export async function commandData<T>(promise: Promise<CommandResult<T>>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new PortProcessCommandError(result.error);
  return result.data;
}

export function portProcessErrorMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  return "端口与进程操作失败，请稍后重试";
}
