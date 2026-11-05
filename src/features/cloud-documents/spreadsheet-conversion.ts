import { read, write, utils, SSF, type CellObject, type WorkBook, type WorkSheet } from "xlsx";
import type { ICellData, IWorkbookData, IStyleData } from "@univerjs/presets";
import type { CloudSpreadsheetFormat } from "../../lib/ipc/bindings";
import { isSpreadsheetName } from "./spreadsheet-formats";

export const spreadsheetLimits = { bytes: 10 * 1024 * 1024, sheets: 10, rows: 10_000, columns: 100, cells: 100_000 } as const;
const errors: Record<number, string> = { 0: "#NULL!", 7: "#DIV/0!", 15: "#VALUE!", 23: "#REF!", 29: "#NAME?", 36: "#NUM!", 42: "#N/A", 43: "#GETTING_DATA" };
const errorCodes = Object.fromEntries(Object.entries(errors).map(([key, value]) => [value, Number(key)]));
function checkSize(bytes: Uint8Array) {
  if (bytes.length > spreadsheetLimits.bytes) throw new Error("表格文件不能超过 10 MiB");
}
function checkZipBudget(bytes: Uint8Array) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let end = bytes.length - 22;
  while (end >= Math.max(0, bytes.length - 65_557) && view.getUint32(end, true) !== 0x06054b50) end--;
  if (end < 0 || end < bytes.length - 65_557 || end + 22 + view.getUint16(end + 20, true) !== bytes.length) throw new Error("表格压缩目录无效");
  const count = view.getUint16(end + 10, true), size = view.getUint32(end + 12, true);
  let position = view.getUint32(end + 16, true), unpacked = 0;
  const start = position;
  if (view.getUint16(end + 4, true) || view.getUint16(end + 6, true) || count > 2048 || position + size > end) throw new Error("表格压缩目录超过限制");
  for (let index = 0; index < count; index++) {
    if (position + 46 > end || view.getUint32(position, true) !== 0x02014b50) throw new Error("表格压缩目录无效");
    unpacked += view.getUint32(position + 24, true);
    position += 46 + view.getUint16(position + 28, true) + view.getUint16(position + 30, true) + view.getUint16(position + 32, true);
    if (unpacked > 32 * 1024 * 1024 || position > end) throw new Error("表格解压内容不能超过 32 MiB");
  }
  if (position !== start + size) throw new Error("表格压缩目录无效");
}
function checkRange(row: number, column: number) {
  if (!Number.isInteger(row) || !Number.isInteger(column) || row < 0 || column < 0 || row >= spreadsheetLimits.rows || column >= spreadsheetLimits.columns) {
    throw new Error("表格超出限制：每张表最多 10,000 行、100 列");
  }
}
function serialize(workbook: IWorkbookData) {
  const content = JSON.stringify(workbook);
  checkSize(new TextEncoder().encode(content));
  return content;
}

/** CSV is imported as literal strings: identifiers and text beginning with '=' stay text. */
export function importSpreadsheet(bytes: Uint8Array, name: string): string {
  checkSize(bytes);
  const extension = name.split(".").pop()?.toLowerCase();
  if (!bytes.length || !isSpreadsheetName(name)) throw new Error("请选择支持的表格文件");
  if (["xlsx", "xlsm", "xlsb", "ods"].includes(extension ?? "")) {
    if (bytes[0] !== 0x50 || bytes[1] !== 0x4b) throw new Error("表格文件格式无效");
    checkZipBudget(bytes);
  }
  if (extension === "xls" && ![0xd0, 0x09].includes(bytes[0]!)) throw new Error("XLS 文件格式无效");
  const csv = extension === "csv" || extension === "tsv";
  const csvText = csv ? new TextDecoder(bytes[0] === 0xff && bytes[1] === 0xfe ? "utf-16le" : bytes[0] === 0xfe && bytes[1] === 0xff ? "utf-16be" : "utf-8", { fatal: true }).decode(bytes) : null;
  const source = read(csvText ?? bytes, { type: csv ? "string" : "array", raw: csv, cellFormula: true, cellNF: true, cellStyles: true, cellDates: false, xlfn: true, sheetStubs: true });
  if (!source.SheetNames.length || source.SheetNames.length > spreadsheetLimits.sheets) throw new Error("每个工作簿必须包含 1 至 10 张工作表");
  const workbook: IWorkbookData = {
    id: crypto.randomUUID(), name: name.replace(/\.[^.]+$/i, ""), appVersion: "1.2.0",
    locale: "zhCN" as IWorkbookData["locale"], styles: {}, sheetOrder: [], sheets: {},
    dateSystem: (source.Workbook?.WBProps?.date1904 ? "date1904" : "date1900") as NonNullable<IWorkbookData["dateSystem"]>,
  };
  let cells = 0;
  source.SheetNames.forEach((sheetName, index) => {
    const sourceSheet = source.Sheets[sheetName]!;
    const range = utils.decode_range(sourceSheet["!ref"] ?? "A1");
    checkRange(range.e.r, range.e.c);
    const id = `sheet${index + 1}`;
    const cellData: NonNullable<IWorkbookData["sheets"][string]["cellData"]> = {};
    for (const address of Object.keys(sourceSheet)) {
      if (address.startsWith("!")) continue;
      const { r, c } = utils.decode_cell(address);
      checkRange(r, c);
      if (++cells > spreadsheetLimits.cells) throw new Error("工作簿最多 100,000 个已用单元格");
      const value = sourceSheet[address] as CellObject;
      const cell: ICellData = {};
      if (value.t === "b") { cell.v = value.v ? 1 : 0; cell.t = 3; }
      else if (value.t === "e") { cell.v = errors[Number(value.v)] ?? "#VALUE!"; cell.t = 1; cell.custom = { spreadsheetError: cell.v }; }
      else if (value.t === "n") { cell.v = Number(value.v); cell.t = 2; }
      else if (value.v != null) { cell.v = String(value.v); cell.t = 1; }
      if (value.f && !csv) cell.f = `=${value.f}`;
      if (value.F) throw new Error("暂不支持数组公式，请先在 Excel 中转换为普通公式或数值");
      if (typeof value.z === "string") cell.s = { n: { pattern: value.z } };
      (cellData[r] ??= {})[c] = cell;
    }
    const merges = sourceSheet["!merges"] ?? [];
    if (merges.length > spreadsheetLimits.cells) throw new Error("合并范围超过限制");
    const mergeData = merges.map(({ s, e }) => { checkRange(s.r, s.c); checkRange(e.r, e.c); return { startRow: s.r, startColumn: s.c, endRow: e.r, endColumn: e.c }; });
    const rowData: NonNullable<IWorkbookData["sheets"][string]["rowData"]> = {};
    (sourceSheet["!rows"] ?? []).forEach((row, r) => { if (row && r < spreadsheetLimits.rows) rowData[r] = { ...(row.hpx != null ? { h: row.hpx } : {}), ...(row.hidden ? { hd: 1 } : {}) }; });
    const columnData: NonNullable<IWorkbookData["sheets"][string]["columnData"]> = {};
    (sourceSheet["!cols"] ?? []).forEach((column, c) => { if (column && c < spreadsheetLimits.columns) columnData[c] = { ...(column.wpx != null ? { w: column.wpx } : {}), ...(column.hidden ? { hd: 1 } : {}) }; });
    workbook.sheetOrder.push(id);
    workbook.sheets[id] = { id, name: sheetName, rowCount: Math.max(1000, range.e.r + 1), columnCount: Math.max(26, range.e.c + 1), cellData, mergeData, rowData, columnData, hidden: source.Workbook?.Sheets?.[index]?.Hidden ?? 0 };
  });
  // An entirely hidden workbook cannot be edited.
  if (workbook.sheetOrder.every(id => workbook.sheets[id]?.hidden)) workbook.sheets[workbook.sheetOrder[0]!]!.hidden = 0;
  return serialize(workbook);
}

function cellStyle(workbook: IWorkbookData, cell: ICellData): IStyleData | null | undefined {
  return (typeof cell.s === "string" ? workbook.styles[cell.s] : cell.s) || undefined;
}

export function exportSpreadsheet(content: string, format: CloudSpreadsheetFormat, activeSheetId?: string): Uint8Array {
  checkSize(new TextEncoder().encode(content));
  const snapshot = JSON.parse(content) as IWorkbookData;
  if (!snapshot.sheetOrder?.length || snapshot.sheetOrder.length > spreadsheetLimits.sheets) throw new Error("工作表数量无效");
  const workbook: WorkBook = { SheetNames: [], Sheets: {}, Workbook: { WBProps: { date1904: snapshot.dateSystem === "date1904" }, Sheets: [] } };
  const ids = format === "csv" ? [activeSheetId ?? snapshot.sheetOrder[0]!] : snapshot.sheetOrder;
  let count = 0;
  for (const id of ids) {
    const sheet = snapshot.sheets[id];
    if (!sheet) throw new Error("要导出的工作表不存在");
    const name = sheet.name ?? "工作表";
    const output: WorkSheet = {};
    let maxRow = 0, maxColumn = 0;
    for (const [row, columns] of Object.entries(sheet.cellData ?? {})) {
      for (const [column, rawCell] of Object.entries(columns ?? {})) {
        const cell = rawCell as ICellData | null;
        if (!cell) continue;
        const r = Number(row), c = Number(column);
        checkRange(r, c);
        if (++count > spreadsheetLimits.cells) throw new Error("工作簿最多 100,000 个已用单元格");
        if (cell.si && !cell.f) throw new Error("存在尚未展开的共享公式，请先完成公式计算再导出");
        const richText = cell.p?.body?.dataStream.replace(/\r\n$/, "");
        const value = richText ?? cell.v;
        if (value == null && !cell.f) continue;
        const result: CellObject = cell.t === 3 ? { t: "b", v: !!value } : typeof value === "number" ? { t: "n", v: value } : { t: "s", v: value == null ? "" : String(value) };
        const sourceError = cell.custom?.spreadsheetError;
        if (sourceError === value && typeof value === "string" && errorCodes[value] != null) { result.t = "e"; result.v = errorCodes[value]!; }
        if (cell.f) {
          if (format === "xlsx") result.f = cell.f.replace(/^=/, "");
          else if (value == null) throw new Error("公式尚无计算结果，请等待计算完成，或导出 XLSX 保留公式");
        }
        const style = cellStyle(snapshot, cell);
        if (style?.n?.pattern) result.z = style.n.pattern;
        output[utils.encode_cell({ r, c })] = result;
        maxRow = Math.max(maxRow, r); maxColumn = Math.max(maxColumn, c);
      }
    }
    output["!merges"] = (sheet.mergeData ?? []).map(range => {
      checkRange(range.endRow, range.endColumn);
      maxRow = Math.max(maxRow, range.endRow); maxColumn = Math.max(maxColumn, range.endColumn);
      return { s: { r: range.startRow, c: range.startColumn }, e: { r: range.endRow, c: range.endColumn } };
    });
    output["!ref"] = utils.encode_range({ s: { r: 0, c: 0 }, e: { r: maxRow, c: maxColumn } });
    output["!cols"] = Array.from({ length: maxColumn + 1 }, (_, c) => ({ ...(sheet.columnData?.[c]?.w != null ? { wpx: sheet.columnData[c]!.w! } : {}), hidden: sheet.columnData?.[c]?.hd === 1 }));
    output["!rows"] = Array.from({ length: maxRow + 1 }, (_, r) => ({ ...(sheet.rowData?.[r]?.h != null ? { hpx: sheet.rowData[r]!.h! } : {}), hidden: sheet.rowData?.[r]?.hd === 1 }));
    utils.book_append_sheet(workbook, output, name);
    workbook.Workbook!.Sheets!.push({ name, Hidden: sheet.hidden ?? 0 });
  }
  // CSV contains displayed values, not formulas. Quote every field and emit UTF-8 BOM for Excel.
  let bytes: Uint8Array;
  if (format === "csv") {
    const sheet = workbook.Sheets[workbook.SheetNames[0]!]!;
    // Date formatting must use the workbook's date system (sheet_to_csv lacks that context).
    for (const key of Object.keys(sheet)) {
      if (key.startsWith("!")) continue;
      const cell = sheet[key] as CellObject;
      if (cell.t === "n" && typeof cell.z === "string") cell.w = SSF.format(cell.z, cell.v as number, { date1904: snapshot.dateSystem === "date1904" });
    }
    bytes = new TextEncoder().encode(`\uFEFF${utils.sheet_to_csv(sheet, { forceQuotes: true, RS: "\r\n" })}`);
  } else bytes = new Uint8Array(write(workbook, { type: "array", bookType: format === "xls" ? "biff8" : "xlsx", compression: true, cellStyles: true }) as ArrayBuffer);
  checkSize(bytes);
  return bytes;
}
