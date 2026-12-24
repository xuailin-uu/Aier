import { useEffect, useState, type ReactNode } from "react";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectItem,
} from "../../components/ui";
import type { PreviewSheet, WorkbookPreviewSource } from "./workbook-preview";

export function WorkbookPreview({
  content,
  format,
  truncated = false,
  truncatedAction,
}: WorkbookPreviewSource & { truncated?: boolean; truncatedAction?: ReactNode }) {
  const [sheets, setSheets] = useState<PreviewSheet[] | null>();
  const [index, setIndex] = useState("0");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    setSheets(undefined);
    const worker = new Worker(new URL("./workbook.worker.ts", import.meta.url), { type: "module" });
    const finish = (value: PreviewSheet[] | null) => {
      window.clearTimeout(timer);
      worker.terminate();
      setSheets(value);
    };
    const timer = window.setTimeout(() => finish(null), 10000);
    worker.onmessage = (event: MessageEvent<PreviewSheet[] | null>) => finish(event.data);
    worker.onerror = () => finish(null);
    worker.postMessage({ format, content } satisfies WorkbookPreviewSource);
    return () => {
      window.clearTimeout(timer);
      worker.terminate();
    };
  }, [attempt, content, format]);
  const sheet = sheets?.[Number(index)];
  if (sheets === undefined)
    return (
      <div className="loading-state file-preview-placeholder" role="status">
        正在读取工作表…
      </div>
    );
  if (!sheet || !sheets)
    return (
      <div className="empty-panel file-preview-placeholder" role="alert">
        无法读取工作表，请检查文件格式或加密状态
        <button type="button" className="button button--secondary" onClick={() => setAttempt(value => value + 1)}>
          重试预览
        </button>
      </div>
    );
  return (
    <section className="file-office-preview">
      <div className="file-office-caption">
        {format === "csv" ? <span>表格预览</span> : <Select value={index} onValueChange={setIndex}>
          <SelectTrigger aria-label="切换工作表" size="sm">
            <SelectValue />
          </SelectTrigger>
          <SelectContent className="file-manager-scroll-surface">
            {sheets.map((item, i) => (
              <SelectItem key={i} value={String(i)}>
                {item.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>}
        {(truncated || sheet.truncated) && <>
          <span role="status">仅显示部分内容</span>
          {truncatedAction}
        </>}
      </div>
      <div className="file-office-table file-manager-scroll-surface" key={index}>
        <Table stickyHeader aria-label={format === "csv" ? "CSV 表格" : sheet.name}>
          <TableHeader>
            <TableRow>
              <TableHead />
              {sheet.columns.map((column) => (
                <TableHead key={column}>{column}</TableHead>
              ))}
            </TableRow>
          </TableHeader>
          <TableBody>
            {sheet.rows.map((row, r) => (
              <TableRow key={r}>
                <TableHead scope="row">{r + 1}</TableHead>
                {row.map((cell, c) => (
                  <TableCell key={c} title={cell}>
                    {cell}
                  </TableCell>
                ))}
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
    </section>
  );
}
