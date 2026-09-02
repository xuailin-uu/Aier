import { describe, expect, it } from "vitest";

import type { AppErrorDto } from "../../lib/ipc/bindings";
import { AiCommandError, commandData, errorMessage } from "./ipc";

describe("ai settings IPC errors", () => {
  it("preserves structured application errors", async () => {
    const detail: AppErrorDto = {
      code: "translation.storage_read_failed",
      message: "无法读取翻译供应商配置",
      retryable: false,
      requestId: "request-1",
      field: null,
    };

    const rejection = commandData(
      Promise.resolve({ status: "error" as const, error: detail }),
    );

    await expect(rejection).rejects.toMatchObject({
      message: detail.message,
      detail,
    });
  });

  it("does not discard raw Tauri command errors", async () => {
    const message = "Command get_translation_settings not found";

    const rejection = commandData(
      Promise.resolve({ status: "error" as const, error: message }),
    );

    await expect(rejection).rejects.toMatchObject({
      message,
      detail: {
        code: "ipc.unexpected_error",
        message,
        retryable: true,
      },
    });
  });

  it("always provides a visible fallback message", () => {
    expect(errorMessage(new Error(""))).toBe("操作失败，请稍后重试");
    expect(errorMessage(null)).toBe("操作失败，请稍后重试");
    expect(errorMessage(new AiCommandError(""))).toBe("操作失败，请稍后重试");
  });
});
