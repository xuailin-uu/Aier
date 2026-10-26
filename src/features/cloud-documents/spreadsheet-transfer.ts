import type { SpreadsheetResult, SpreadsheetTask } from "./spreadsheet-worker";

let running = false;
/** One conversion per window; completion, error, timeout and page unmount all terminate it. */
export function convertSpreadsheet(task: SpreadsheetTask, signal: AbortSignal): Promise<Exclude<SpreadsheetResult, { type: "error" }>> {
  if (running) return Promise.reject(new Error("已有表格正在转换"));
  if (signal.aborted) return Promise.reject(new Error("表格转换已取消"));
  running = true;
  return new Promise((resolve, reject) => {
    let worker: Worker;
    try { worker = new Worker(new URL("./spreadsheet-worker.ts", import.meta.url), { type: "module" }); }
    catch (error) { running = false; reject(error); return; }
    const cleanup = () => { clearTimeout(timer); signal.removeEventListener("abort", abort); worker.terminate(); running = false; };
    const abort = () => { cleanup(); reject(new Error("表格转换已取消")); };
    const timer = setTimeout(() => { cleanup(); reject(new Error("表格转换超过 30 秒，请缩小文件后重试")); }, 30_000);
    signal.addEventListener("abort", abort, { once: true });
    worker.onmessage = (event: MessageEvent<SpreadsheetResult>) => {
      cleanup();
      if (event.data.type === "error") reject(new Error(event.data.message));
      else resolve(event.data);
    };
    worker.onerror = () => { cleanup(); reject(new Error("表格转换失败，请检查文件是否损坏或加密")); };
    worker.onmessageerror = () => { cleanup(); reject(new Error("无法读取表格转换结果")); };
    try { worker.postMessage(task); } catch (error) { cleanup(); reject(error); }
  });
}
