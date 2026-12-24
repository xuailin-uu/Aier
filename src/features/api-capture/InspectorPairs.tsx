import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import type { CaptureHeader } from "../../lib/ipc/bindings";

export function InspectorPairs({ pairs, search }: { pairs: CaptureHeader[]; search: string }) {
  const query = search.toLowerCase();
  const values = query ? pairs.filter(h => `${h.name} ${h.value}`.toLowerCase().includes(query)) : pairs;
  return <div className="capture-pairs">
    <Table stickyHeader>
      <TableHeader><TableRow><TableHead>名称</TableHead><TableHead>值</TableHead></TableRow></TableHeader>
      <TableBody>{values.map((header, index) =>
        <TableRow key={`${index}-${header.name}`}>
          <TableCell>{header.name}</TableCell><TableCell>{header.value || "—"}</TableCell>
        </TableRow>
      )}</TableBody>
    </Table>
    {!values.length && <p className="empty-panel capture-empty">没有匹配的数据</p>}
  </div>;
}
