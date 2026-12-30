import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { attachmentName, attachmentSize } from "./attachment-label";
import { Attachment, AttachmentPreview, AttachmentRemove, Attachments } from "./attachments";

describe("对话附件", () => {
  it("仅缩短长名称，保留前缀、版本和扩展名", () => {
    expect(attachmentName("数据.xlsx")).toBe("数据.xlsx");
    expect(attachmentName("展示方案-2026-12-30-补充资料-最终版本.pdf")).toMatch(/^展示方案.*….*版本\.pdf$/);
    expect(attachmentName("🌊".repeat(30))).toBe("🌊".repeat(14) + "…" + "🌊".repeat(7));
  });

  it.each([[0, "0 B"], [1023, "1023 B"], [1024, "1 KB"], [2516582, "2.4 MB"]] as const)(
    "%i 字节显示为 %s", (bytes, expected) => expect(attachmentSize(bytes)).toBe(expected),
  );

  it.each(["PDF", "xlsx", "docx", "pptx"])("草稿与历史共用 %s 标记，只有草稿可移除", (ext) => {
    const filename = "项目附件." + ext;
    const data = { id: "1", type: "file", filename, mediaType: "application/octet-stream", byteSize: 0, url: "" } as const;
    for (const draft of [false, true]) {
      const html = renderToStaticMarkup(
        <Attachments variant="grid">
          <Attachment data={data} {...(draft ? { onRemove: () => {} } : {})}>
            <AttachmentPreview />
            <AttachmentRemove />
          </Attachment>
        </Attachments>,
      );
      expect(html).toContain(`aria-label="${filename}"`);
      expect(html).toContain(`data-format="${ext.toUpperCase()}"`);
      expect(html.includes("移除附件")).toBe(draft);
      expect(html).not.toContain("title=");
    }
  });
});
