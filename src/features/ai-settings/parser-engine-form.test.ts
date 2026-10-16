import { describe, expect, it } from "vitest";

import type { MarkItDownSettings, MinerUSettings } from "../../lib/ipc/bindings";
import {
  markItDownConfigFrom,
  markItDownDraftFrom,
  minerUApiKeyChange,
  minerUConfigFrom,
  minerUDraftFrom,
  validateMarkItDownDraft,
  validateMinerUDraft,
} from "./parser-engine-form";

const untested = {
  status: "untested" as const,
  lastTestedAt: null,
  lastLatencyMs: null,
  lastResultCode: null,
  lastResultMessage: null,
  lastResultDetails: null,
};

const markItDownSettings: MarkItDownSettings = {
  config: { executablePath: "markitdown", timeoutSeconds: 30 },
  test: untested,
  updatedAt: "2026-01-01T00:00:00Z",
};

const minerUSettings: MinerUSettings = {
  config: {
    mode: "api",
    executablePath: "mineru",
    apiBaseUrl: "https://mineru.example.com",
    tier: "standard",
    timeoutSeconds: 45,
  },
  hasApiKey: true,
  test: untested,
  updatedAt: "2026-01-01T00:00:00Z",
};

describe("parser engine settings form", () => {
  it("round-trips generated settings without exposing a stored API key", () => {
    const markDraft = markItDownDraftFrom(markItDownSettings);
    const minerDraft = minerUDraftFrom(minerUSettings);

    expect(markItDownConfigFrom(markDraft)).toEqual(markItDownSettings.config);
    expect(minerUConfigFrom(minerDraft)).toEqual(minerUSettings.config);
    expect(minerDraft).toMatchObject({ apiKey: "", hasSavedApiKey: true });
    expect(minerUApiKeyChange(minerDraft)).toEqual({ type: "unchanged" });
  });

  it("maps a replacement and explicit clear to typed secret changes", () => {
    const draft = minerUDraftFrom(minerUSettings);
    draft.apiKeyDirty = true;
    draft.apiKey = "new-key";
    expect(minerUApiKeyChange(draft)).toEqual({ type: "replace", value: "new-key" });
    draft.apiKey = "";
    expect(minerUApiKeyChange(draft)).toEqual({ type: "clear" });
  });

  it("rejects arbitrary executable names and out-of-range timeouts", () => {
    expect(
      validateMarkItDownDraft({
        executablePath: "powershell.exe",
        timeoutSeconds: "4",
      }),
    ).toMatchObject({
      executablePath: expect.any(String),
      timeoutSeconds: expect.any(String),
    });
    expect(
      validateMarkItDownDraft({
        executablePath: "C:\\Python\\Scripts\\markitdown.exe",
        timeoutSeconds: "120",
      }),
    ).toEqual({});
  });

  it("accepts only a MinerU service root for API mode", () => {
    const draft = minerUDraftFrom(minerUSettings);
    expect(validateMinerUDraft(draft)).toEqual({});
    draft.apiBaseUrl = "https://key@mineru.example.com/v1?unsafe=true";
    expect(validateMinerUDraft(draft).apiBaseUrl).toBeTruthy();
  });

  it("validates only the active MinerU invocation mode", () => {
    const draft = minerUDraftFrom(minerUSettings);
    draft.mode = "local";
    draft.apiBaseUrl = "not a URL";
    draft.executablePath = "C:\\MinerU\\mineru-kit.exe";
    expect(validateMinerUDraft(draft)).toEqual({});
  });
});
