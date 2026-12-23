import { read, utils, type CellObject } from "xlsx";

export type PreviewSheet = { name: string; rows: string[][]; columns: string[]; truncated: boolean };
export type WorkbookPreviewSource = { format: "workbook" | "csv"; content: string };

const CSV_PREVIEW_CHARACTERS = 1024 * 1024;

export function workbookPreview(content: string, format: WorkbookPreviewSource["format"] = "workbook"): PreviewSheet[] {
  const csv = format === "csv";
  const sample = csv ? content.slice(0, CSV_PREVIEW_CHARACTERS) : content;
  // A sep directive makes SheetJS use CSV even if the first cell looks like HTML.
  const source = csv && !/^sep=.\r?\n/.test(sample) ? "sep=,\n" + sample : sample;
  const input = read(source, {
    type: csv ? "string" : "base64",
    raw: csv,
    sheetRows: 101,
    cellHTML: false,
    cellFormula: !csv,
    bookVBA: false,
  });
  const visible = input.SheetNames.filter((_, index) => !input.Workbook?.Sheets?.[index]?.Hidden);
  if (!visible.length) throw new Error("没有可见的工作表");
  let remaining = 256 * 1024;
  return visible.slice(0, 10).map((name) => {
    const sheet = input.Sheets[name];
    if (!sheet) throw new Error("无法读取工作表");
    const end = utils.decode_range(sheet["!fullref"] ?? sheet["!ref"] ?? "A1").e;
    const columns = Array.from({ length: Math.min(end.c + 1, 26) }, (_, c) => utils.encode_col(c));
    const rows: string[][] = [];
    let truncated = sample.length < content.length || visible.length > 10 || end.r >= 100 || end.c >= 26;
    for (let r = 0; r <= Math.min(end.r, 99); r++) {
      if (!remaining) {
        truncated = true;
        break;
      }
      rows.push(
        columns.map((_, c) => {
          const cell = sheet[utils.encode_cell({ r, c })] as CellObject | undefined;
          if (!cell) return "";
          const text = cell.v == null && cell.f ? "=" + cell.f : utils.format_cell(cell);
          const value = text.slice(0, Math.min(remaining, 512));
          remaining -= value.length;
          if (value.length < text.length) truncated = true;
          return value;
        }),
      );
    }
    return { name, columns, rows, truncated };
  });
}
