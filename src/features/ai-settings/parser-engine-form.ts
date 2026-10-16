import type {
  MarkItDownConfig,
  MarkItDownSettings,
  MinerUConfig,
  MinerUInvocationMode,
  MinerUSettings,
  MinerUTier,
  ParserSecretChange,
} from "../../lib/ipc/bindings";

export type ParserEngineFieldErrors = Partial<
  Record<"apiBaseUrl" | "apiKey" | "executablePath" | "timeoutSeconds", string>
>;

export type MarkItDownDraft = {
  executablePath: string;
  timeoutSeconds: string;
};

export type MinerUDraft = {
  mode: MinerUInvocationMode;
  executablePath: string;
  apiBaseUrl: string;
  apiKey: string;
  apiKeyDirty: boolean;
  hasSavedApiKey: boolean;
  tier: MinerUTier;
  timeoutSeconds: string;
};

export function markItDownDraftFrom(settings: MarkItDownSettings): MarkItDownDraft {
  return {
    executablePath: settings.config.executablePath,
    timeoutSeconds: String(settings.config.timeoutSeconds),
  };
}

export function minerUDraftFrom(settings: MinerUSettings): MinerUDraft {
  return {
    mode: settings.config.mode,
    executablePath: settings.config.executablePath,
    apiBaseUrl: settings.config.apiBaseUrl,
    apiKey: "",
    apiKeyDirty: false,
    hasSavedApiKey: settings.hasApiKey,
    tier: settings.config.tier,
    timeoutSeconds: String(settings.config.timeoutSeconds),
  };
}

export function validateMarkItDownDraft(
  draft: MarkItDownDraft,
): ParserEngineFieldErrors {
  const errors: ParserEngineFieldErrors = {};
  if (!hasExecutableName(draft.executablePath, ["markitdown", "markitdown.exe"])) {
    errors.executablePath = "可执行文件名必须为 markitdown 或 markitdown.exe。";
  }
  if (parseTimeout(draft.timeoutSeconds) === null) {
    errors.timeoutSeconds = "超时时间必须是 5 到 120 秒的整数。";
  }
  return errors;
}

export function validateMinerUDraft(draft: MinerUDraft): ParserEngineFieldErrors {
  const errors: ParserEngineFieldErrors = {};
  if (
    draft.mode === "local" &&
    !hasExecutableName(draft.executablePath, [
      "mineru",
      "mineru.exe",
      "mineru-kit",
      "mineru-kit.exe",
    ])
  ) {
    errors.executablePath = "可执行文件名必须为 mineru 或 mineru-kit（可含 .exe）。";
  }
  if (draft.mode === "api" && !isApiRootUrl(draft.apiBaseUrl)) {
    errors.apiBaseUrl = "请输入不含路径、查询和凭证的 HTTP(S) 服务根地址。";
  }
  if (new TextEncoder().encode(draft.apiKey).length > 16 * 1024) {
    errors.apiKey = "API Key 超过 16 KiB 上限。";
  }
  if (parseTimeout(draft.timeoutSeconds) === null) {
    errors.timeoutSeconds = "超时时间必须是 5 到 120 秒的整数。";
  }
  return errors;
}

export function markItDownConfigFrom(draft: MarkItDownDraft): MarkItDownConfig {
  return {
    executablePath: draft.executablePath.trim(),
    timeoutSeconds: parseTimeout(draft.timeoutSeconds) ?? 30,
  };
}

export function minerUConfigFrom(draft: MinerUDraft): MinerUConfig {
  return {
    mode: draft.mode,
    executablePath: draft.executablePath.trim(),
    apiBaseUrl: draft.apiBaseUrl.trim().replace(/\/$/, ""),
    tier: draft.tier,
    timeoutSeconds: parseTimeout(draft.timeoutSeconds) ?? 30,
  };
}

export function minerUApiKeyChange(draft: MinerUDraft): ParserSecretChange {
  if (!draft.apiKeyDirty) return { type: "unchanged" };
  return draft.apiKey ? { type: "replace", value: draft.apiKey } : { type: "clear" };
}

function parseTimeout(value: string): number | null {
  if (!/^\d+$/.test(value.trim())) return null;
  const parsed = Number(value);
  return Number.isInteger(parsed) && parsed >= 5 && parsed <= 120 ? parsed : null;
}

function hasExecutableName(value: string, allowedNames: readonly string[]): boolean {
  const normalized = value.trim().replaceAll("\\", "/");
  if (!normalized || /[\u0000-\u001f\u007f]/.test(normalized)) return false;
  const fileName = normalized.split("/").at(-1)?.toLocaleLowerCase() ?? "";
  return allowedNames.includes(fileName);
}

function isApiRootUrl(value: string): boolean {
  try {
    const url = new URL(value.trim());
    return (
      (url.protocol === "http:" || url.protocol === "https:") &&
      Boolean(url.hostname) &&
      !url.username &&
      !url.password &&
      (url.pathname === "/" || url.pathname === "") &&
      !url.search &&
      !url.hash
    );
  } catch {
    return false;
  }
}
