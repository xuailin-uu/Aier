import { commands, type AppErrorDto } from "../../lib/ipc/bindings";

export type CommandResult<T> =
  | { status: "ok"; data: T }
  | { status: "error"; error: AppErrorDto };

export class PromptCommandError extends Error {
  readonly detail: AppErrorDto;

  constructor(detail: AppErrorDto) {
    super(detail.message);
    this.name = "PromptCommandError";
    this.detail = detail;
  }
}

export async function commandData<T>(promise: Promise<CommandResult<T>>): Promise<T> {
  const result = await promise;
  if (result.status === "error") throw new PromptCommandError(result.error);
  return result.data;
}

export function promptErrorMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  return "提示词操作失败，请稍后重试";
}

export type MetadataAction =
  | { type: "create"; name: string }
  | { type: "rename"; id: string; name: string }
  | { type: "delete"; id: string };

export async function commitPromptMetadata(kind: "category" | "tag", action: MetadataAction) {
  switch (action.type) {
    case "create":
      return commandData(kind === "category"
        ? commands.createPromptCategory({ name: action.name })
        : commands.createPromptTag({ name: action.name }));
    case "rename":
      return commandData(kind === "category"
        ? commands.updatePromptCategory({ categoryId: action.id, name: action.name })
        : commands.updatePromptTag({ tagId: action.id, name: action.name }));
    case "delete":
      return commandData(kind === "category"
        ? commands.deletePromptCategory({ categoryId: action.id })
        : commands.deletePromptTag({ tagId: action.id }));
  }
}
