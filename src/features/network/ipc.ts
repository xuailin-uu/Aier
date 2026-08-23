import type { AppErrorDto } from "../../lib/ipc/bindings";

type CommandResult<T> =
  | { status: "ok"; data: T }
  | { status: "error"; error: AppErrorDto };

export class NetworkCommandError extends Error {
  readonly detail: AppErrorDto;

  constructor(detail: AppErrorDto) {
    super(detail.message);
    this.name = "NetworkCommandError";
    this.detail = detail;
  }
}

export async function networkCommandData<T>(promise: Promise<CommandResult<T>>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new NetworkCommandError(result.error);
  return result.data;
}

export function networkErrorMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  return "网络操作失败，请稍后重试";
}
