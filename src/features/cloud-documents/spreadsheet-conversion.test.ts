import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { read, utils, write } from "xlsx";
import type { IWorkbookData } from "@univerjs/presets";
import { exportSpreadsheet, importSpreadsheet, spreadsheetLimits } from "./spreadsheet-conversion";

const fixture = (name: string) => new Uint8Array(readFileSync(new URL(`../../../test/fixtures/cloud-documents/spreadsheets/${name}`, import.meta.url)));
const parsed = (name = "sample.xlsx") => JSON.parse(importSpreadsheet(fixture(name), name)) as IWorkbookData;

describe("spreadsheet import/edit/export", () => {
  for (const input of ["xls", "xlsx", "csv"] as const) {
    for (const output of ["xls", "xlsx", "csv"] as const) {
      it(`${input} → edit → ${output} → read`, () => {
        const snapshot = parsed(`sample.${input}`);
        const data = snapshot.sheets[snapshot.sheetOrder[0]!]!.cellData!;
        expect(data[1]?.[0]?.v).toBe("00123");
        expect(data[1]?.[1]?.v).toBe("中文商品");
        data[1]![1] = { v: "编辑后的中文", t: 1 };
        data[1]![2] = { v: 7, t: 2 };
        data[1]![4] = { v: 87.5, t: 2, f: "=C2*D2" };
        const bytes = exportSpreadsheet(JSON.stringify(snapshot), output);
        const decoded = read(bytes, { type: "array", raw: output === "csv", cellNF: true });
        const sheet = decoded.Sheets[decoded.SheetNames[0]!]!;
        expect(sheet.A2.v).toBe("00123");
        expect(sheet.B2.v).toBe("编辑后的中文");
        expect(String(sheet.C2.v)).toBe("7");
        expect(String(sheet.E2.v)).toBe("87.5");
        expect(sheet.H2.v).toBe('逗号,引号"与\n换行');
        expect(decoded.SheetNames.length).toBe(input === "csv" || output === "csv" ? 1 : 2);
        if (output === "xlsx") expect(sheet.E2.f).toBe("C2*D2");
        else expect(sheet.E2.f).toBeUndefined();
      });
    }
  }
  it("preserves XLSX merges, booleans, number formats, dimensions and cross-sheet formulas", () => {
    const snapshot = parsed();
    const out = read(exportSpreadsheet(JSON.stringify(snapshot), "xlsx"), { type: "array", cellNF: true, cellStyles: true });
    const data = out.Sheets["数据"]!;
    expect(data.F2).toMatchObject({ t: "b", v: true });
    expect(data.G2).toMatchObject({ t: "n", v: 46321, z: "yyyy-mm-dd" });
    expect(data["!merges"]).toEqual([{ s: { r: 3, c: 0 }, e: { r: 3, c: 1 } }]);
    expect(data["!cols"]?.[1]?.wpx).toBeCloseTo(160, -1);
    expect(data["!rows"]?.[0]?.hpx).toBe(28);
    expect(out.Sheets["说明"]!.B2.f).toBe("'数据'!E2");
  });
  it("exports the active sheet to CSV and preserves CSV literals on reimport", () => {
    const snapshot = parsed();
    const bytes = exportSpreadsheet(JSON.stringify(snapshot), "csv", snapshot.sheetOrder[1]);
    expect([...bytes.slice(0, 3)]).toEqual([239, 187, 191]);
    expect(new TextDecoder().decode(bytes)).toContain("第二张工作表");
    expect(new TextDecoder().decode(bytes)).not.toContain("中文商品");
    const edge = JSON.parse(importSpreadsheet(fixture("edge-cases.csv"), "edge-cases.csv")) as IWorkbookData;
    expect(edge.sheets.sheet1?.cellData?.[1]?.[0]?.v).toBe("00123");
    expect(edge.sheets.sheet1?.cellData?.[2]?.[1]).toMatchObject({ v: "=SUM(A1:A2)", t: 1 });
    expect(edge.sheets.sheet1?.cellData?.[2]?.[1]?.f).toBeUndefined();
  });
  it("preserves the 1904 date system", () => {
    const book = utils.book_new();
    utils.book_append_sheet(book, utils.aoa_to_sheet([[{ t: "n", v: 0, z: "yyyy-mm-dd" }]]), "日期");
    book.Workbook = { WBProps: { date1904: true } };
    const content = importSpreadsheet(new Uint8Array(write(book, { type: "array", bookType: "xlsx" })), "dates.xlsx");
    expect(JSON.parse(content).dateSystem).toBe("date1904");
    expect(new TextDecoder().decode(exportSpreadsheet(content, "csv"))).toContain("1904-01-01");
    expect(read(exportSpreadsheet(content, "xlsx")).Workbook?.WBProps?.date1904).toBe(true);
  });
  it("rejects damaged, wrong-format, oversized and over-budget input", () => {
    expect(() => importSpreadsheet(new Uint8Array(), "empty.xlsx")).toThrow();
    expect(() => importSpreadsheet(new TextEncoder().encode("not a workbook"), "bad.xlsx")).toThrow();
    expect(() => importSpreadsheet(new Uint8Array(spreadsheetLimits.bytes + 1), "big.xls")).toThrow("10 MiB");
    const book = utils.book_new();
    const sheet = utils.aoa_to_sheet([[1]]); sheet["!ref"] = "A1:A10001";
    utils.book_append_sheet(book, sheet, "超限");
    expect(() => importSpreadsheet(new Uint8Array(write(book, { type: "array", bookType: "xlsx" })), "over.xlsx")).toThrow("10,000");
  });
  it("rejects missing formula results for value-only exports", () => {
    const snapshot = parsed(); snapshot.sheets.sheet1!.cellData![1]![4] = { f: "=C2*D2" };
    expect(() => exportSpreadsheet(JSON.stringify(snapshot), "xls")).toThrow("计算结果");
    expect(() => exportSpreadsheet(JSON.stringify(snapshot), "csv")).toThrow("计算结果");
    expect(() => exportSpreadsheet(JSON.stringify(snapshot), "xlsx")).not.toThrow();
  });
});
