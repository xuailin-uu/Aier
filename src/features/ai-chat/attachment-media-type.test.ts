import { describe, expect, it } from "vitest";

import { inferAttachmentMediaType } from "./attachment-media-type";

describe("inferAttachmentMediaType", () => {
  it("normalizes TypeScript's Windows MPEG-TS MIME", () => {
    expect(inferAttachmentMediaType("message.ts", "video/mp2t")).toBe(
      "application/typescript",
    );
  });

  it("normalizes text extensions with missing or non-standard MIME values", () => {
    expect(inferAttachmentMediaType("config.yaml", "application/x-yaml")).toBe(
      "application/yaml",
    );
    expect(inferAttachmentMediaType("main.rs", "")).toBe("text/plain");
  });

  it("preserves supported MIME values and infers image MIME from extensions", () => {
    expect(inferAttachmentMediaType("photo.bin", "image/png")).toBe("image/png");
    expect(inferAttachmentMediaType("photo.webp", "")).toBe("image/webp");
  });

  it("does not disguise unsupported files as text", () => {
    expect(inferAttachmentMediaType("archive.exe", "application/x-msdownload")).toBe(
      "application/x-msdownload",
    );
  });
});
