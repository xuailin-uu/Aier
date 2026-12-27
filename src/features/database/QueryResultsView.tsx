import * as Tabs from "../../components/ui/ResponsiveTabs";
import { useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";

import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { databaseValueText, isNullDatabaseValue, type QueryResult, type QueryResultSet } from "./query-results";

export function QueryResultsView({ result, visible }: { result: QueryResult | undefined; visible: boolean }) {
  const [selected, setSelected] = useState("0");
  const value = selected === "messages" || result?.sets[Number(selected)] ? selected : result?.sets.length ? "0" : "messages";
  const active = result?.sets[Number(value)];
  return <div className="database-results">
    <Tabs.Root value={value} onValueChange={setSelected} className="database-results__tabs">
      <div className="database-results__header">
        <Tabs.List aria-label="查询结果与消息" className="database-results__list">
          {result?.sets.map((set, index) => <Tabs.Trigger key={index} value={String(index)}>结果 {index + 1} · {set.rows.length} 行</Tabs.Trigger>)}
          <Tabs.Trigger value="messages">消息{result?.summary?.error ? " · 失败" : ""}</Tabs.Trigger>
        </Tabs.List>
        <span className="database-results__summary" role="status" title={result?.message}>{result?.busy ? "执行中…" : result?.summary ? `${result.summary.rows} 行 · ${result.summary.elapsedMs} ms · ${result.summary.statementsCompleted} 条` : ""}</span>
      </div>
      {active && <Tabs.Content value={value} className="database-results__panel"><ResultTable result={active} visible={visible} /></Tabs.Content>}
      <Tabs.Content value="messages" className="database-results__panel database-results__messages"><pre>{visible && (result?.message ?? "")}{visible && result?.summary?.truncated ? "\n结果已截断" : ""}</pre></Tabs.Content>
    </Tabs.Root>
  </div>;
}

function ResultTable({ result, visible }: { result: QueryResultSet; visible: boolean }) {
  const scroll = useRef<HTMLDivElement>(null);
  const scrollOffset = useRef(0);
  const virtual = useVirtualizer({ enabled: visible, initialOffset: () => scrollOffset.current, count: result.rows.length, getScrollElement: () => scroll.current, estimateSize: () => 32, overscan: 6 });
  const items = virtual.getVirtualItems();
  const top = items[0]?.start ?? 0;
  const bottom = items.length ? virtual.getTotalSize() - (items.at(-1)?.end ?? 0) : 0;
  return <div ref={scroll} onScroll={event => { if (visible) scrollOffset.current = event.currentTarget.scrollTop; }} className="database-results__scroll"><Table stickyHeader style={{ width: Math.max(result.columns.length * 200, 400) }}><TableHeader><TableRow>{result.columns.map((column, index) => <TableHead key={index}>{column.name}<small>{column.nativeType}</small></TableHead>)}</TableRow></TableHeader><TableBody>
    {top > 0 && <TableRow aria-hidden="true"><TableCell colSpan={result.columns.length} style={{ height: top, padding: 0 }} /></TableRow>}
    {items.map(({ index }) => <TableRow key={index}>{(result.rows[index] ?? []).map((value, column) => { const text = databaseValueText(value); return <TableCell key={column}><span className="database-results__cell" data-null={isNullDatabaseValue(value) || undefined} title={text}>{text.slice(0, 300)}{text.length > 300 ? "…" : ""}</span></TableCell>; })}</TableRow>)}
    {bottom > 0 && <TableRow aria-hidden="true"><TableCell colSpan={result.columns.length} style={{ height: bottom, padding: 0 }} /></TableRow>}
    {result.rows.length === 0 && <TableRow><TableCell colSpan={Math.max(result.columns.length, 1)}>没有结果行。</TableCell></TableRow>}
  </TableBody></Table></div>;
}
