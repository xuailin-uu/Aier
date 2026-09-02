import type { AppErrorDto } from "../../lib/ipc/bindings";

export type CommandResult<T> =
  | { status: "ok"; data: T }
  | { status: "error"; error: unknown };

const fallbackErrorMessage = "操作失败，请稍后重试";

function messageFromUnknown(error: unknown): string {
  if (typeof error === "string" && error.trim()) return error.trim();
  if (error instanceof Error && error.message.trim()) return error.message.trim();
  if (typeof error === "object" && error !== null && "message" in error) {
    const message = Reflect.get(error, "message");
    if (typeof message === "string" && message.trim()) return message.trim();
  }
  return fallbackErrorMessage;
}

function appErrorFromUnknown(error: unknown): AppErrorDto {
  if (typeof error === "object" && error !== null) {
    const code = Reflect.get(error, "code");
    const message = Reflect.get(error, "message");
    const retryable = Reflect.get(error, "retryable");
    const requestId = Reflect.get(error, "requestId");
    const field = Reflect.get(error, "field");
    if (
      typeof code === "string" &&
      typeof message === "string" &&
      typeof retryable === "boolean" &&
      typeof requestId === "string" &&
      (typeof field === "string" || field === null)
    ) {
      return { code, message, retryable, requestId, field };
    }
  }
  return {
    code: "ipc.unexpected_error",
    message: messageFromUnknown(error),
    retryable: true,
    requestId: "",
    field: null,
  };
}

export class AiCommandError extends Error {
  readonly detail: AppErrorDto;

  constructor(error: unknown) {
    const detail = appErrorFromUnknown(error);
    super(detail.message);
    this.name = "AiCommandError";
    this.detail = detail;
  }
}

export async function commandData<T>(promise: Promise<CommandResult<T>>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new AiCommandError(result.error);
  return result.data;
}

export function errorMessage(error: unknown): string {
  return messageFromUnknown(error);
}
