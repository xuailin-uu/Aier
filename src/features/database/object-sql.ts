import type { DatabaseEngine } from "../../lib/ipc/bindings";
import type { ObjectTarget } from "./ObjectBrowser";

export const objectLabels = { views: "视图", functions: "函数", indexes: "索引", collections: "集合" };
export function quoteObject(engine: DatabaseEngine, value: string) {
  return engine === "mySql" ? `\`${value.replaceAll("`", "``")}\`` : `"${value.replaceAll('"', '""')}"`;
}
export function objectSql(engine: DatabaseEngine, target: ObjectTarget, drop = false): string {
  const quote = (value: string) => quoteObject(engine, value);
  const name = target.name ?? { views: "new_view", functions: "new_function", indexes: "new_index", collections: "new_collection" }[target.kind];
  const qualified = engine === "sqlite" ? quote(name) : `${quote(target.schema ?? target.database)}.${quote(name)}`;
  if (drop) {
    if (target.kind === "functions" && engine === "postgresql") {
      if (!target.details[1]) throw new Error("缺少函数参数签名，请刷新对象树后重试。");
      return `DROP FUNCTION ${target.details[1]};`;
    }
    return `DROP ${target.kind === "views" ? "VIEW" : target.kind === "indexes" ? "INDEX" : "FUNCTION"} ${qualified};`;
  }
  if (target.kind === "views") return `CREATE VIEW ${qualified} AS\nSELECT 1 AS value;`;
  if (target.kind === "indexes") {
    const index = engine === "sqlite" ? qualified : quote(name);
    const table = quote(target.details[1] ?? "table_name");
    const on = engine === "sqlite" ? table : `${quote(target.schema ?? target.database)}.${table}`;
    return `CREATE INDEX ${index}\nON ${on} (${quote("column_name")});`;
  }
  return engine === "postgresql" ? `CREATE FUNCTION ${qualified}()\nRETURNS integer\nLANGUAGE sql\nAS $$\n  SELECT 1;\n$$;` : `CREATE FUNCTION ${qualified}()\nRETURNS INT\nDETERMINISTIC\nRETURN 1;`;
}
