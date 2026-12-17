import { TableCell } from "../../components/ui";
import type { CaptureSummary } from "../../lib/ipc/bindings";
import { displayCaptureUrl, formatSize, serverIp } from "./model";

export function captureSearchPattern(search: string) {
  const term = search.trim();
  return term ? new RegExp('(' + term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + ')', "iu") : null;
}

export function renderCaptureCells(row: CaptureSummary, pattern: RegExp | null) {
  // Formatting may hide the matching port or normalize the URL. Keep the hit visible.
  function highlight(display: string, original = display) {
    if (!pattern) return display;
    const text = !pattern.test(display) && pattern.test(original) ? original : display;
    return text.split(pattern).map((part, index) => index % 2 ? <mark key={index}>{part}</mark> : part);
  }
  const source = row.collectionSource;
  const application = source ? "集合 · 跟随调试" : row.application ?? "未知应用";
  const url = displayCaptureUrl(row.url);
  const ip = serverIp(row.serverAddress);
  return <>
    <TableCell>{row.id}</TableCell>
    <TableCell>{highlight(row.method)}</TableCell>
    <TableCell title={url}>{highlight(url, row.url)}</TableCell>
    <TableCell>{row.status === null ? "—" : highlight(String(row.status))}</TableCell>
    <TableCell title={ip}>{highlight(ip || "—", row.serverAddress)}</TableCell>
    <TableCell title={source ? "集合接口 " + source.nodeId + " · 执行 " + source.executionId : row.application ?? "无法识别发起请求的应用程序"}>
      {highlight(application, row.application ?? "")}
    </TableCell>
    <TableCell>{row.durationMs} ms</TableCell>
    <TableCell>{formatSize(row.size)}</TableCell>
  </>;
}
