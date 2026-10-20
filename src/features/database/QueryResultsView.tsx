import { useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Dialog, Tabs } from "radix-ui";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { databaseValueText, type QueryResult, type QueryResultSet } from "./query-results";

export function QueryResultsView({ result }: { result: QueryResult | undefined }) {
  const [selected, setSelected] = useState("0");
  const [preview, setPreview] = useState<string | null>(null);
  const active = result?.sets[Number(selected)];
  return <div className="database-results">
    <p className="database-results__message" role={result?.summary?.error ? "alert" : "status"}>{result?.message ?? "运行后在此查看结果。"}{result?.summary?.truncated ? " · 结果已截断" : ""}</p>
    <Tabs.Root value={selected} onValueChange={setSelected} className="database-results__tabs"><Tabs.List aria-label="结果集" className="database-results__list">{result?.sets.map((set, index) => <Tabs.Trigger key={index} value={String(index)}>结果 {index + 1} · {set.rows.length} 行{set.affectedRows !== "0" ? ` · 影响 ${set.affectedRows}` : ""}</Tabs.Trigger>)}</Tabs.List>{active && <Tabs.Content value={selected} className="database-results__panel"><ResultTable result={active} onPreview={setPreview} /></Tabs.Content>}</Tabs.Root>
    <Dialog.Root open={preview !== null} onOpenChange={(open) => { if (!open) setPreview(null); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content database-value-dialog"><Dialog.Title className="dialog-title">只读值预览</Dialog.Title><Dialog.Description className="dialog-description">保留原始数值或类型表示；带截断标记的内容不代表完整值。</Dialog.Description><textarea aria-label="查询值" readOnly value={preview ?? ""} /><div className="dialog-actions"><Dialog.Close asChild><button className="button button--secondary">关闭</button></Dialog.Close></div></Dialog.Content></Dialog.Portal></Dialog.Root>
  </div>;
}
function ResultTable({ result, onPreview }: { result: QueryResultSet; onPreview: (value: string) => void }) {
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: result.rows.length, getScrollElement: () => scroll.current, estimateSize: () => 32, overscan: 6 });
  const items = virtual.getVirtualItems();
  const top = items[0]?.start ?? 0;
  const bottom = items.length ? virtual.getTotalSize() - (items.at(-1)?.end ?? 0) : 0;
  return <div ref={scroll} className="database-results__scroll"><Table style={{ width: Math.max(result.columns.length * 200, 400) }}><TableHeader><TableRow>{result.columns.map((column, index) => <TableHead key={index}>{column.name}<small>{column.nativeType}</small></TableHead>)}</TableRow></TableHeader><TableBody>
    {top > 0 && <TableRow aria-hidden="true"><TableCell colSpan={result.columns.length} style={{ height: top, padding: 0 }} /></TableRow>}
    {items.map(({ index }) => <TableRow key={index}>{(result.rows[index] ?? []).map((value, column) => { const text = databaseValueText(value); return <TableCell key={column}><button className="database-results__cell" data-null={value.type === "null" || undefined} aria-label={`第 ${index + 1} 行 ${(result.columns[column]?.name ?? String(column + 1))}，查看完整预览`} onClick={() => onPreview(text)}>{text.slice(0, 300)}{text.length > 300 ? "…" : ""}</button></TableCell>; })}</TableRow>)}
    {bottom > 0 && <TableRow aria-hidden="true"><TableCell colSpan={result.columns.length} style={{ height: bottom, padding: 0 }} /></TableRow>}
    {result.rows.length === 0 && <TableRow><TableCell colSpan={Math.max(result.columns.length, 1)}>没有结果行。</TableCell></TableRow>}
  </TableBody></Table></div>;
}
