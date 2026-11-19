import { format, type SqlLanguage } from "sql-formatter";
import type { DatabaseEngine } from "../../lib/ipc/bindings";

export type SqlFormatRequest = { sql: string; engine: DatabaseEngine };
export type SqlFormatResult = { sql: string } | { error: "syntax" | "size" };

const dialects: Record<DatabaseEngine, SqlLanguage> = {
  mySql: "mysql", postgresql: "postgresql", sqlite: "sqlite", mongoDb: "sql", redis: "sql",
};

self.onmessage = ({ data }: MessageEvent<SqlFormatRequest>) => {
  try {
    if (new TextEncoder().encode(data.sql).length > 1024 * 1024) { self.postMessage({ error: "size" } satisfies SqlFormatResult); return; }
    const sql = format(data.sql, { language: dialects[data.engine], tabWidth: 2, keywordCase: "upper" });
    if (new TextEncoder().encode(sql).length > 1024 * 1024) { self.postMessage({ error: "size" } satisfies SqlFormatResult); return; }
    self.postMessage({ sql } satisfies SqlFormatResult);
  } catch {
    // Parser errors can contain SQL literals; keep them out of UI feedback and logs.
    self.postMessage({ error: "syntax" } satisfies SqlFormatResult);
  }
};
