import { exportSpreadsheet, importSpreadsheet } from "./spreadsheet-conversion";
import type { CloudSpreadsheetFormat } from "../../lib/ipc/bindings";

export type SpreadsheetTask = { type: "import"; name: string; bytes: Uint8Array } | { type: "export"; content: string; format: CloudSpreadsheetFormat; activeSheetId?: string };
export type SpreadsheetResult = { type: "import"; content: string } | { type: "export"; bytes: Uint8Array } | { type: "error"; message: string };
self.onmessage = (event: MessageEvent<SpreadsheetTask>) => {
  try {
    const task = event.data;
    const result: SpreadsheetResult = task.type === "import"
      ? { type: "import", content: importSpreadsheet(task.bytes, task.name) }
      : { type: "export", bytes: exportSpreadsheet(task.content, task.format, task.activeSheetId) };
    self.postMessage(result);
  } catch (error) {
    self.postMessage({ type: "error", message: error instanceof Error ? error.message : "表格转换失败" } satisfies SpreadsheetResult);
  }
};
