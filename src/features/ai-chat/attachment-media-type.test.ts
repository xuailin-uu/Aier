import { describe, expect, it } from "vitest";

import {
  attachmentMediaKind,
  CHAT_ATTACHMENT_INPUT_ACCEPT,
  IMAGE_ATTACHMENT_INPUT_ACCEPT,
  inferAttachmentMediaType,
  pastedImageFiles,
} from "./attachment-media-type";

const supportedExtensions = [
  ["css", "text/css", "text"],
  ["gif", "image/gif", "image"],
  ["go", "text/plain", "text"],
  ["java", "text/plain", "text"],
  ["jpeg", "image/jpeg", "image"],
  ["jpg", "image/jpeg", "image"],
  ["js", "application/javascript", "text"],
  ["json", "application/json", "text"],
  ["jsx", "application/javascript", "text"],
  ["md", "text/markdown", "text"],
  ["png", "image/png", "image"],
  ["py", "text/plain", "text"],
  ["rs", "text/plain", "text"],
  ["ts", "application/typescript", "text"],
  ["tsx", "application/typescript", "text"],
  ["txt", "text/plain", "text"],
  ["webp", "image/webp", "image"],
  ["yaml", "application/yaml", "text"],
  ["yml", "application/yaml", "text"],
] as const;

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

  it("uses the same policy for MIME values, extensions, and the file picker", () => {
    expect(attachmentMediaKind("photo.bin", "image/png")).toBe("image");
    expect(attachmentMediaKind("main.rs", "")).toBe("text");
    expect(attachmentMediaKind("archive.exe", "application/x-msdownload")).toBeNull();

    for (const [extension, mediaType, kind] of supportedExtensions) {
      expect(inferAttachmentMediaType(`file.${extension}`, "")).toBe(mediaType);
      expect(attachmentMediaKind(`file.${extension}`, "")).toBe(kind);
      expect(CHAT_ATTACHMENT_INPUT_ACCEPT.split(",")).toContain(`.${extension}`);
      if (kind === "image") {
        expect(IMAGE_ATTACHMENT_INPUT_ACCEPT.split(",")).toContain(`.${extension}`);
      }
    }
  });
});

describe("pastedImageFiles", () => {
  it("keeps supported images, ignores text files, and names clipboard screenshots", () => {
    const image = new File(["image"], "", { type: "image/png" });
    const text = new File(["text"], "notes.txt", { type: "text/plain" });
    const clipboardData = {
      files: [] as unknown as FileList,
      items: {
        0: { kind: "file", getAsFile: () => image },
        1: { kind: "file", getAsFile: () => text },
        length: 2,
      } as unknown as DataTransferItemList,
    };

    const files = pastedImageFiles(clipboardData, 1234);

    expect(files).toHaveLength(1);
    expect(files[0]?.name).toBe("clipboard-1234.png");
    expect(files[0]?.type).toBe("image/png");
  });

  it("falls back to clipboard files when items do not contain files", () => {
    const image = new File(["image"], "capture.webp", { type: "image/webp" });
    const clipboardData = {
      files: {
        0: image,
        length: 1,
      } as unknown as FileList,
      items: {
        length: 0,
      } as unknown as DataTransferItemList,
    };

    expect(pastedImageFiles(clipboardData)).toEqual([image]);
  });
});
