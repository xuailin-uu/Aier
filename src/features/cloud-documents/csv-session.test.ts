import { describe, expect, it, vi } from "vitest";
import type { IWorkbookData } from "@univerjs/presets";
import { CsvDocumentSession, isCsvDocument } from "./csv-session";
import { exportSpreadsheet, importSpreadsheet } from "./spreadsheet-conversion";
import type { convertSpreadsheet } from "./spreadsheet-transfer";
import type { SnapshotEditorHandle } from "./snapshot-editor";

const converter = (): typeof convertSpreadsheet => vi.fn<typeof convertSpreadsheet>(async (task, signal) => {
  if (signal.aborted) throw new Error("已取消");
  return task.type === "import" ? { type: "import", content: importSpreadsheet(task.bytes, task.name) } : { type: "export", bytes: exportSpreadsheet(task.content, task.format, task.activeSheetId) };
});
function editor(content: string) {
  let dirty = true;
  return { flush: vi.fn(async () => { dirty = false; return content; }), hasPendingChanges: () => dirty } satisfies SnapshotEditorHandle;
}
const csv = '编号,名称,备注\r\n00123,中文商品,"逗号,引号""与\n换行"\r\n00001,=SUM(A1:A2),文本\r\n';
const signal = () => new AbortController().signal;

describe("CSV documents in Univer", () => {
  it("routes existing text and opaque CSV documents without treating folders as sheets", () => {
    expect(isCsvDocument({ kind: "text", name: "data.csv" })).toBe(true);
    expect(isCsvDocument({ kind: "binary", name: "data.CSV" })).toBe(true);
    expect(isCsvDocument({ kind: "folder", name: "folder.csv" })).toBe(false);
    expect(isCsvDocument({ kind: "text", name: "data.csv.txt" })).toBe(false);
  });
  it("parses Chinese, quoted newlines, leading zeroes and formula-like literals into actual Univer cells", async () => {
    const session = new CsvDocumentSession(csv, "上传.csv", false, converter());
    const snapshot = JSON.parse(await session.load(signal())) as IWorkbookData;
    const cells = snapshot.sheets[snapshot.sheetOrder[0]!]!.cellData!;
    expect(cells[1]?.[0]).toMatchObject({ v: "00123", t: 1 });
    expect(cells[1]?.[1]?.v).toBe("中文商品");
    expect(cells[1]?.[2]?.v).toBe('逗号,引号"与\n换行');
    expect(cells[2]?.[1]).toMatchObject({ v: "=SUM(A1:A2)", t: 1 });
    expect(cells[2]?.[1]?.f).toBeUndefined();
  });
  it("does not rewrite an unchanged CSV when saving or leaving the page", async () => {
    const convert = converter();
    const session = new CsvDocumentSession(csv, "data.csv", false, convert);
    await session.load(signal());
    const clean = { flush: vi.fn(), hasPendingChanges: () => false };
    expect(await session.flush(clean, signal())).toBe(csv);
    expect(clean.flush).not.toHaveBeenCalled();
    expect(convert).toHaveBeenCalledTimes(1);
    expect(session.hasPendingChanges(clean)).toBe(false);
  });
  it("serializes edited cells back to CSV and reopens them without a snapshot copy", async () => {
    const session = new CsvDocumentSession(csv, "data.csv", false, converter());
    const workbook = JSON.parse(await session.load(signal())) as IWorkbookData;
    workbook.sheets[workbook.sheetOrder[0]!]!.cellData![1]![1] = { v: "已编辑😀", t: 1 };
    const view = editor(JSON.stringify(workbook));
    const saved = await session.flush(view, signal());
    expect(saved.startsWith("{")).toBe(false);
    const reopened = JSON.parse(await new CsvDocumentSession(saved, "data.csv", false, converter()).load(signal())) as IWorkbookData;
    expect(reopened.sheets.sheet1?.cellData?.[1]?.[1]?.v).toBe("已编辑😀");
    expect(reopened.sheets.sheet1?.cellData?.[1]?.[0]?.v).toBe("00123");
    expect(session.hasPendingChanges(view)).toBe(false);
    expect(await session.flush(view, signal())).toBe(saved);
  });
  it("retains the dirty snapshot when CSV export fails so retry cannot lose edits", async () => {
    const convert = converter();
    let fail = true;
    const session = new CsvDocumentSession(csv, "data.csv", false, async (task, signal) => {
      if (task.type === "export" && fail) { fail = false; throw new Error("fixture conversion failed"); }
      return convert(task, signal);
    });
    const workbook = JSON.parse(await session.load(signal())) as IWorkbookData;
    workbook.sheets.sheet1!.cellData![1]![1] = { v: "重试后保存", t: 1 };
    const view = editor(JSON.stringify(workbook));
    await expect(session.flush(view, signal())).rejects.toThrow("conversion failed");
    expect(session.hasPendingChanges(view)).toBe(true);
    expect(await session.flush(view, signal())).toContain("重试后保存");
    expect(view.flush).toHaveBeenCalledTimes(1);
  });
  it("rejects extra worksheets instead of silently dropping their data", async () => {
    const session = new CsvDocumentSession(csv, "data.csv", false, converter());
    const workbook = JSON.parse(await session.load(signal())) as IWorkbookData;
    workbook.sheetOrder.push("sheet2");
    await expect(session.flush(editor(JSON.stringify(workbook)), signal())).rejects.toThrow("只能保存一张工作表");
    expect(session.hasPendingChanges(null)).toBe(true);
  });
  it("opens empty CSV as a blank sheet and preserves the empty file until edited", async () => {
    const session = new CsvDocumentSession("", "empty.csv", false, converter());
    const workbook = JSON.parse(await session.load(signal())) as IWorkbookData;
    expect(workbook.sheetOrder).toHaveLength(1);
    expect(await session.flush(null, signal())).toBe("");
  });
  it.each(["utf8", "utf8Bom", "utf16le", "utf16be"] as const)("preserves %s encoding for opaque CSV revisions", async encoding => {
    let bytes: Buffer;
    if (encoding === "utf8") bytes = Buffer.from(csv, "utf8");
    else if (encoding === "utf8Bom") bytes = Buffer.from(`\uFEFF${csv}`, "utf8");
    else {
      bytes = Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(csv, "utf16le")]);
      if (encoding === "utf16be") bytes.swap16();
    }
    const original = bytes.toString("base64");
    const session = new CsvDocumentSession(original, "opaque.CSV", true, converter());
    const workbook = JSON.parse(await session.load(signal())) as IWorkbookData;
    expect(await session.flush(null, signal())).toBe(original);
    workbook.sheets.sheet1!.cellData![1]![1] = { v: "修改中文😀", t: 1 };
    const saved = Buffer.from(await session.flush(editor(JSON.stringify(workbook)), signal()), "base64");
    const label = encoding === "utf16le" ? "utf-16le" : encoding === "utf16be" ? "utf-16be" : "utf-8";
    expect(new TextDecoder(label).decode(saved)).toContain("修改中文😀");
    if (encoding !== "utf8") expect([...saved.subarray(0, encoding === "utf8Bom" ? 3 : 2)]).toEqual([...bytes.subarray(0, encoding === "utf8Bom" ? 3 : 2)]);
    const reopened = JSON.parse(importSpreadsheet(saved, "reopened.csv")) as IWorkbookData;
    expect(reopened.sheets.sheet1!.cellData![1]?.[1]?.v).toBe("修改中文😀");
  });
});
