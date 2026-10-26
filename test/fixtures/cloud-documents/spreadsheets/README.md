# 表格转换测试文件

由 scripts/generate-spreadsheet-fixtures.mjs 生成。

- sample.xlsx：两张工作表，中文、前导零、数字、布尔、日期、普通及跨表公式、合并单元格、行列尺寸。
- sample.xls：同组数据的 BIFF8 文件，公式保存为计算值。
- sample.csv：第一张表的显示值。
- edge-cases.csv：UTF-8 BOM、前导零、引号、逗号、单元格内换行、以等号开头的普通文本。

测试在内存中模拟修改单元格，再导出三种格式并重新读取核对；源测试文件不覆盖。
