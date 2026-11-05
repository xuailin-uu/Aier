import { describe, expect, it } from "vitest";
import { createLibraryMock } from "./library-mock";
import type { CloudDocument } from "../../lib/ipc/bindings";
import { cloudFilePreview } from "./file-preview";
import { sandboxedHtmlDocument } from "../../lib/html-preview";

function document(name: string, content: string, binary = false) {
  const fixture = createLibraryMock();
  const value = fixture.invoke("create_cloud_document", { request: { name, parentId: null, kind: binary ? "binary" : "text" } }) as CloudDocument;
  return { ...value, content };
}
describe("cloud stored-file preview", () => {
  it("previews UTF-8 HTML and preserves the source without saving", () => {
    const source = "<html><body>中文预览</body></html>";
    expect(cloudFilePreview(document("page.html", source))).toEqual({ kind: "webpage", text: source, dataUrl: "" });
    expect(cloudFilePreview(document("page.HTML", btoa(String.fromCharCode(...new TextEncoder().encode(source))), true))?.text).toBe(source);
  });
  it("decodes UTF-16 binary HTML with its BOM", () => {
    expect(cloudFilePreview(document("page.htm", btoa(String.fromCharCode(0xff, 0xfe, 0x2d, 0x4e)), true))?.text).toBe("中");
  });
  it("maps binary images to their MIME type and encodes text SVG as UTF-8", () => {
    expect(cloudFilePreview(document("photo.PNG", "aGVsbG8=", true))?.dataUrl).toBe("data:image/png;base64,aGVsbG8=");
    const preview = cloudFilePreview(document("image.svg", "<svg>中文</svg>"))!;
    expect(preview.kind).toBe("image"); expect(preview.dataUrl).toMatch(/^data:image\/svg\+xml;base64,/);
    expect(new TextDecoder().decode(Uint8Array.from(atob(preview.dataUrl.split(",")[1]!), value => value.charCodeAt(0)))).toBe("<svg>中文</svg>");
  });
  it("leaves spreadsheets and editable text to their existing editors", () => {
    expect(cloudFilePreview(document("book.csv", "a,b"))).toBeNull();
    expect(cloudFilePreview(document("note.txt", "正文"))).toBeNull();
  });
  for (const [name, kind, mime] of [["document.pdf", "pdf", "application/pdf"], ["recording.wav", "audio", "audio/wav"], ["clip.mp4", "video", "video/mp4"]] as const) {
    it(`passes ${kind} bytes unchanged to the shared viewer`, () => {
      expect(cloudFilePreview(document(name, "aGVsbG8=", true))).toEqual({ kind, text: "", dataUrl: `data:${mime};base64,aGVsbG8=` });
    });
  }
  it("keeps HTML scripts, forms and network resources outside the preview policy", () => {
    const content = sandboxedHtmlDocument("<head></head><script>alert(1)</script>");
    expect(content).toContain("default-src 'none'"); expect(content).toContain("form-action 'none'"); expect(content).toContain("img-src data: blob:"); expect(content.indexOf("Content-Security-Policy")).toBeLessThan(content.indexOf("<script>"));
  });
});
