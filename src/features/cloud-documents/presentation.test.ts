import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { createElement } from "react";
import { CloudDocumentIcon, documentDisplayName, documentSize, documentDate, documentFileType } from "./presentation";

describe("cloud document presentation", () => {
  it.each(["report.CSV", "book.xlsx", "legacy.XLS", "macro.xlsm", "binary.xlsb", "open.ods", "table.tsv"])("classifies %s as a spreadsheet independently of storage kind", name => {
    expect(documentFileType({ kind: "binary", name })).toBe("sheet");
    expect(documentFileType({ kind: "text", name })).toBe("sheet");
  });
  it.each(["photo.PNG", "photo.jpeg", "photo.webp", "drawing.svg", "photo.avif", "photo.heic"])("classifies %s as an image", name => {
    expect(documentFileType({ kind: "binary", name })).toBe("image");
  });
  it("reserves the text-file label for TXT and preserves folder identity", () => {
    expect(documentFileType({ kind: "text", name: "note.TXT" })).toBe("text");
    expect(documentFileType({ kind: "text", name: "app.json" })).toBe("other");
    expect(documentFileType({ kind: "text", name: "index.HTML" })).toBe("webpage");
    expect(documentFileType({ kind: "folder", name: "folder.csv" })).toBe("folder");
  });
  it.each(["note.md", "note.univer.json", "note.drawnix", "note.drwanix", "note.MD", "note.univer-docs.json", "note.univer-slides.json"])("hides supported extension in %s", name => {
    expect(documentDisplayName({ name, kind: "text" })).toBe("note");
  });
  it("preserves folders and other extensions", () => {
    expect(documentDisplayName({ name: "folder.md", kind: "folder" })).toBe("folder.md");
    expect(documentDisplayName({ name: "config.json", kind: "text" })).toBe("config.json");
    expect(documentDisplayName({ name: "note.md.txt", kind: "text" })).toBe("note.md.txt");
  });
  it.each(["sheet", "document", "slides"] as const)("uses raster Office icon for %s snapshots", kind => {
    const icon = renderToStaticMarkup(createElement(CloudDocumentIcon, { kind, name: "重命名后没有后缀" }));
    expect(icon).toContain("data-office-icon=");
    expect(icon).toContain(".png");
    expect(icon).not.toContain("<svg");
  });
  it("formats byte boundaries and absent visit dates", () => {
    expect(documentSize(1023)).toBe("1023 B"); expect(documentSize(1024)).toBe("1.0 KB");
    expect(documentSize(1048576)).toBe("1.0 MB"); expect(documentDate(null)).toBe("—"); expect(documentDate("invalid")).toBe("—");
  });
  it("uses the file manager icon mapping for Markdown and other extensions", () => {
    expect(renderToStaticMarkup(createElement(CloudDocumentIcon, { kind: "markdown", name: "notes.md" }))).toContain('data-vscode-icon="markdown"');
    expect(renderToStaticMarkup(createElement(CloudDocumentIcon, { kind: "text", name: "index.html" }))).toContain('data-vscode-icon="html"');
  });
});

it("目录开合只切换线性图标，保留自定义颜色", () => {
  for (const expanded of [false, true]) {
    const icon = renderToStaticMarkup(createElement(CloudDocumentIcon, {
      kind: "folder", name: "示例", expanded, folderColor: "blue",
    }));
    expect(icon).toContain('fill="none"');
    expect(icon).toContain('data-folder-color="blue"');
    expect(icon.includes("lucide-folder-open")).toBe(expanded);
  }
});
