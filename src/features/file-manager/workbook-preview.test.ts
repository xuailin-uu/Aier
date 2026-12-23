import { describe, it, expect } from "vitest";
import { utils, write } from "xlsx";
import { workbookPreview } from "./workbook-preview";

describe("workbook preview", () => {
  it.each(["xlsx", "xls", "xlsb", "xlsm", "ods"] as const)("reads %s cells and sheet names as text", (bookType) => {
    const book = utils.book_new();
    utils.book_append_sheet(
      book,
      utils.aoa_to_sheet([
        ["中文", "<script>"],
        [42, 0],
      ]),
      "订单",
    );
    utils.book_append_sheet(book, utils.aoa_to_sheet([["下一页"]]), "销售");
    const sheets = workbookPreview(write(book, { type: "base64", bookType }) as string);
    expect(sheets.map((s) => s.name)).toEqual(["订单", "销售"]);
    expect(sheets[0]?.rows).toEqual([
      ["中文", "<script>"],
      ["42", "0"],
    ]);
  });
  it("previews CSV as literal cells with escaped delimiters and embedded newlines", () => {
    const [sheet] = workbookPreview('<script>,编号,描述\r\n=1+1,001,"逗号,引号""\r\n下一行"', "csv");
    expect(sheet?.rows).toEqual([
      ["<script>", "编号", "描述"],
      ["=1+1", "001", '逗号,引号"\r\n下一行'],
    ]);
    expect(sheet?.truncated).toBe(false);
  });

  it("marks CSV previews that exceed the shared table display budget", () => {
    const [sheet] = workbookPreview("001,记录\n".repeat(101), "csv");
    expect(sheet?.rows).toHaveLength(100);
    expect(sheet?.truncated).toBe(true);
  });

  it("bounds rows and cells without expanding a sparse sheet", () => {
    const book = utils.book_new();
    utils.book_append_sheet(book, utils.aoa_to_sheet(Array.from({ length: 110 }, () => ["a".repeat(600)])), "large");
    const [sheet] = workbookPreview(write(book, { type: "base64", bookType: "xlsx" }) as string);
    expect(sheet?.truncated).toBe(true);
    expect(sheet?.rows.length).toBeLessThanOrEqual(100);
    expect(sheet?.rows[0]?.[0]).toHaveLength(512);
  });
});
