import { describe, expect, it } from "vitest";

import {
  agentAttachmentAccept, attachmentMediaKind, attachmentUsage, chatAttachmentAccept,
  CHAT_ATTACHMENT_INPUT_ACCEPT,
  IMAGE_ATTACHMENT_INPUT_ACCEPT,
  inferAttachmentMediaType,
  inputFile,
  pastedAttachmentFiles,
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
  it.each(["mp4", "webm", "m4v", "mov", "avi", "mkv", "ogv"])("keeps %s video on the Agent binary path", ext => {
    const name = "录屏." + ext.toUpperCase();
    expect(agentAttachmentAccept("responses").split(",")).toContain("." + ext);
    expect(IMAGE_ATTACHMENT_INPUT_ACCEPT.split(",")).not.toContain("." + ext);
    expect(inferAttachmentMediaType(name, "video/" + ext)).toBe("application/x-toolbox-binary");
    expect(attachmentMediaKind(name, "")).toBe("file");
  });

  it("offers local archives on every chat interface and keeps them out of image editing", () => {
    for (const ext of [".zip", ".tar", ".gz", ".tgz"]) {
      const fileName = "upload" + ext;
      const mediaType = inferAttachmentMediaType(fileName, "application/octet-stream");
      expect(attachmentMediaKind(fileName, mediaType)).toBe("file");
      expect(attachmentUsage([{ fileName, mediaType, byteSize: 123 }], false, "anthropicMessages", false).warning).toBeFalsy();
      for (const format of ["anthropicMessages", "chatCompletions", "responses"] as const) {
        expect(chatAttachmentAccept(format).split(",")).toContain(ext);
      }
      expect(IMAGE_ATTACHMENT_INPUT_ACCEPT.split(",")).not.toContain(ext);
    }
  });

  it.each(["App.vue", "notes.mdx", "ui.svelte", "project__Dockerfile", "Makefile", "file.hpp", "query.graphql",
    "types.mts", "app.cjs", "demo.ipynb", "tsconfig.jsonc", "icon.svg", "rpc.proto"])("treats %s as source text", name => {
    expect(attachmentMediaKind(name, "")).toBe("text");
  });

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

describe("pastedAttachmentFiles", () => {
  it("keeps text files alongside unnamed clipboard screenshots", () => {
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

    const files = pastedAttachmentFiles(clipboardData, 1234);

    expect(files).toHaveLength(2);
    expect(files[1]).toBe(text);
    expect(files[0]?.name).toBe("clipboard-1234.png");
    expect(files[0]?.type).toBe("image/png");
  });

  it("uses the full file list once, preserving order and picker validation", () => {
    const files = ["报告.pdf", "data.xlsx", "readme.md", "main.ts", "archive.exe"]
      .map(name => new File(["data"], name));
    const pasted = pastedAttachmentFiles({
      files: files as unknown as FileList,
      items: [{ kind: "file", getAsFile: () => files[0] }] as unknown as DataTransferItemList,
    });
    expect(pasted.map(file => file.name)).toEqual(files.map(file => file.name));
    const inputs = pasted.map(inputFile);
    expect(attachmentUsage(inputs.slice(0, 4), false, "responses").warning).toBe("");
    expect(attachmentUsage(inputs, false, "responses").warning).toContain("archive.exe");
    expect(attachmentUsage(inputs, false, "chatCompletions").warning).toContain("data.xlsx");
  });

  it("leaves ordinary text and inaccessible items to native paste", () => {
    expect(pastedAttachmentFiles({
      files: [] as unknown as FileList,
      items: [{ kind: "string" }, { kind: "file", getAsFile: () => null }] as unknown as DataTransferItemList,
    })).toEqual([]);
  });

  it("names unnamed documents using their own media type", () => {
    const pdf = new File(["pdf"], "", { type: "application/pdf" });
    const files = pastedAttachmentFiles({
      files: [pdf, pdf] as unknown as FileList,
      items: [] as unknown as DataTransferItemList,
    }, 1234);
    expect(files.map(file => file.name)).toEqual(["clipboard-1234.pdf", "clipboard-1234-2.pdf"]);
  });
});

describe("OpenAI 附件预算", () => {
  const file = (mediaType: string, byteSize: number) => ({ fileName: "fixture", mediaType, byteSize });
  const mb = 1024 * 1024;
  const image = file("image/jpeg", 1024);
  const pdf = file("application/pdf", 25 * mb);
  it("区分 Responses 文件、Chat Completions PDF 和视觉能力", () => {
    for (const ext of ["pdf", "doc", "docx", "xlsx", "xls", "ppt", "pptx", "odt", "rtf", "csv", "tsv", "iif"]) {
      expect(attachmentMediaKind("a." + ext, "")).toBe("file");
      expect(chatAttachmentAccept("responses").split(",")).toContain("." + ext);
      expect(chatAttachmentAccept("chatCompletions").split(",").includes("." + ext)).toBe(ext === "pdf");
    }
    expect(attachmentUsage([pdf], false, "chatCompletions", false).warning).toContain("视觉");
    expect(attachmentUsage([file("text/csv", 1)], false, "chatCompletions").warning).toContain("Responses");
    expect(attachmentUsage([pdf], false, "anthropicMessages").warning).toBeTruthy();
    expect(attachmentUsage([pdf], false, "responses").warning).toBe("");
  });
  it("文件单个严格小于 50 MB、合计可等于 50 MB，图片独立计算", () => {
    expect(attachmentUsage([file("text/plain", 50 * mb)]).warning).toBeTruthy();
    expect(attachmentUsage([file("text/plain", 50 * mb - 1)]).warning).toBe("");
    expect(attachmentUsage([pdf, pdf, image]).warning).toBe("");
    expect(attachmentUsage([pdf, pdf, file("text/plain", 1)]).warning).toBeTruthy();
    expect(attachmentUsage(Array(100).fill(file("text/plain", 8))).warning).toBe("");
  });
  it("分别验证图片载荷、数量及编辑接口", () => {
    expect(attachmentUsage(Array(1500).fill(image)).warning).toBe("");
    expect(attachmentUsage(Array(1501).fill(image)).warning).toContain("1500");
    expect(attachmentUsage([file("image/png", 384 * mb)]).warning).toContain("512");
    expect(attachmentUsage(Array(16).fill(image), true).warning).toBe("");
    expect(attachmentUsage(Array(17).fill(image), true).warning).toContain("16");
    expect(attachmentUsage([file("image/gif", 3)], true).warning).toBeTruthy();
  });
});
