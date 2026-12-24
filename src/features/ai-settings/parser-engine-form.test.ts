import { describe, expect, it } from "vitest";

import type { MarkItDownSettings, MinerUSettings } from "../../lib/ipc/bindings";
import {
  markItDownConfigFrom,
  markItDownDraftFrom,
  minerUApiKeyChange,
  minerUConfigFrom,
  minerUDraftFrom,
  minerUDraftMatchesSaved,
  normalizeMinerUApiBaseUrl,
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

  it("only shows the saved test snapshot for the matching MinerU configuration", () => {
    const draft = minerUDraftFrom(minerUSettings);
    expect(minerUDraftMatchesSaved(draft, minerUSettings)).toBe(true);
    expect(minerUDraftMatchesSaved({ ...draft, mode: "local" }, minerUSettings)).toBe(false);
    expect(minerUDraftMatchesSaved({ ...draft, apiKeyDirty: true }, minerUSettings)).toBe(false);
    expect(minerUDraftMatchesSaved({ ...draft, timeoutSeconds: "0" }, minerUSettings)).toBe(false);
    expect(minerUDraftMatchesSaved({ ...draft, apiBaseUrl: "https://other.example.com" }, minerUSettings)).toBe(false);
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

  it("normalizes MinerU v4 endpoint URLs and rejects unsafe API URLs", () => {
    for (const [input, expected] of [
      ["https://mineru.example.com/", "https://mineru.example.com"],
      ["https://mineru.net", "https://mineru.net"],
      ["https://mineru.net/api/v4", "https://mineru.net"],
      ["https://mineru.net/api/v4/extract/task", "https://mineru.net"],
      ["https://mineru.net/api/v4/extract/task/", "https://mineru.net"],
      ["https://mineru.net/api/v4/extract/task/batch", "https://mineru.net"],
      ["https://mineru.net/api/v4/file-urls/batch", "https://mineru.net"],
      ["https://mineru.net/api/v4/extract-results/batch", "https://mineru.net"],
      [
        "https://proxy.example.com/mineru/api/v4/extract/task",
        "https://proxy.example.com/mineru",
      ],
    ] as const) {
      const draft = minerUDraftFrom(minerUSettings);
      draft.apiBaseUrl = input;
      expect(validateMinerUDraft(draft)).toEqual({});
      expect(normalizeMinerUApiBaseUrl(input)).toBe(expected);
      expect(minerUConfigFrom(draft).apiBaseUrl).toBe(expected);
    }

    for (const invalid of [
      "ftp://mineru.example.com",
      "https://key@mineru.example.com/v1?unsafe=true",
      "https://mineru.example.com/api/v4?token=abc",
      "https://mineru.example.com/api/v4#frag",
    ]) {
      const draft = minerUDraftFrom(minerUSettings);
      draft.apiBaseUrl = invalid;
      expect(validateMinerUDraft(draft).apiBaseUrl).toBeTruthy();
    }
  });

  it("validates only the active MinerU invocation mode", () => {
    const draft = minerUDraftFrom(minerUSettings);
    draft.mode = "local";
    draft.apiBaseUrl = "not a URL";
    draft.executablePath = "C:\\MinerU\\mineru-kit.exe";
    expect(validateMinerUDraft(draft)).toEqual({});
  });
});
