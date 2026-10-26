import { mkdirSync, writeFileSync } from "node:fs";
import { utils, write } from "xlsx";

const directory = new URL("../test/fixtures/cloud-documents/spreadsheets/", import.meta.url);
mkdirSync(directory, { recursive: true });
const workbook = utils.book_new();
const data = utils.aoa_to_sheet([
  ["编号", "商品", "数量", "单价", "金额", "启用", "日期", "备注"],
  ["00123", "中文商品", 3, 12.5, { t: "n", v: 37.5, f: "C2*D2", z: "0.00" }, true, { t: "n", v: 46321, z: "yyyy-mm-dd" }, '逗号,引号"与\n换行'],
  ["00002", "负数与零", 0, -2.75, { t: "n", v: 0, f: "C3*D3" }, false, "", "=原样文本"],
  ["合并说明", null, null, null, null, null, null, "末列"],
]);
data["!merges"] = [{ s: { r: 3, c: 0 }, e: { r: 3, c: 1 } }];
data["!cols"] = [{ wpx: 100 }, { wpx: 160 }];
data["!rows"] = [{ hpx: 28 }];
utils.book_append_sheet(workbook, data, "数据");
utils.book_append_sheet(workbook, utils.aoa_to_sheet([["第二张工作表", 42], ["跨表公式", { t: "n", f: "'数据'!E2", v: 37.5 }]]), "说明");
for (const [extension, bookType] of [["xlsx", "xlsx"], ["xls", "biff8"], ["csv", "csv"]]) {
  writeFileSync(new URL(`sample.${extension}`, directory), write(workbook, { type: "buffer", bookType, sheet: "数据", compression: true }));
}
writeFileSync(new URL("edge-cases.csv", directory), '\uFEFF编号,文本,空值\r\n00123,"逗号,引号""与\n换行",\r\n00002,=SUM(A1:A2),\r\n');
writeFileSync(new URL("README.md", directory), `# 表格转换测试文件\n\n由 scripts/generate-spreadsheet-fixtures.mjs 生成。\n\n- sample.xlsx：两张工作表，中文、前导零、数字、布尔、日期、普通及跨表公式、合并单元格、行列尺寸。\n- sample.xls：同组数据的 BIFF8 文件，公式保存为计算值。\n- sample.csv：第一张表的显示值。\n- edge-cases.csv：UTF-8 BOM、前导零、引号、逗号、单元格内换行、以等号开头的普通文本。\n\n测试在内存中模拟修改单元格，再导出三种格式并重新读取核对；源测试文件不覆盖。\n`);
console.log("Generated 4 spreadsheet fixtures.");
