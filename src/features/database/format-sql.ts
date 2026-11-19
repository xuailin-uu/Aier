import type { SqlFormatRequest, SqlFormatResult } from "./sql-format-worker";

let running = false;

/** At most one formatter per window; every completion path terminates its worker. */
export function formatSql(request: SqlFormatRequest, signal: AbortSignal): Promise<string> {
  if (running) return Promise.reject(new Error("SQL 正在美化，请稍候"));
  if (signal.aborted) return Promise.reject(new Error("SQL 美化已取消"));
  running = true;
  return new Promise((resolve, reject) => {
    let worker: Worker;
    try { worker = new Worker(new URL("./sql-format-worker.ts", import.meta.url), { type: "module" }); }
    catch { running = false; reject(new Error("无法启动 SQL 美化，请重试")); return; }
    let settled = false;
    const cleanup = () => { if (settled) return false; settled = true; clearTimeout(timer); signal.removeEventListener("abort", abort); worker.terminate(); running = false; return true; };
    const abort = () => { if (cleanup()) reject(new Error("SQL 美化已取消")); };
    const timer = setTimeout(() => { if (cleanup()) reject(new Error("SQL 美化超时，请缩小 SQL 后重试")); }, 5_000);
    signal.addEventListener("abort", abort, { once: true });
    worker.onmessage = ({ data }: MessageEvent<SqlFormatResult>) => {
      if (!cleanup()) return;
      if ("error" in data) reject(new Error(data.error === "size" ? "美化后的 SQL 超过 1 MiB，请缩小 SQL 后重试" : "无法美化 SQL，请检查语法和所选数据库类型"));
      else resolve(data.sql);
    };
    worker.onerror = worker.onmessageerror = () => { if (cleanup()) reject(new Error("SQL 美化失败，请重试")); };
    try { worker.postMessage(request); } catch { if (cleanup()) reject(new Error("无法读取 SQL 内容")); }
  });
}
