// Keep file classification and the bounded SheetJS importer on the same whitelist.
export const spreadsheetExtensions = ["csv", "tsv", "xls", "xlsx", "xlsm", "xlsb", "ods"] as const;
export function isSpreadsheetName(name: string) {
  return spreadsheetExtensions.some(extension => name.toLowerCase().endsWith(`.${extension}`));
}
