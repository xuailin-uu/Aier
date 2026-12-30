import { useVirtualizer } from "@tanstack/react-virtual";
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { KnowledgeBase } from "../../lib/ipc/bindings";
import { readPageMetadata, usePageMetadata } from "../../lib/workspace-resources";

type Position = { filter: string; search: string; offset: number };

export function KnowledgeCardGrid({ bases, filter, search, children }: {
  bases: KnowledgeBase[];
  filter: string;
  search: string;
  children: (base: KnowledgeBase) => ReactNode;
}) {
  const viewport = useRef<HTMLDivElement>(null);
  const grid = useRef<HTMLDivElement>(null);
  const [{ columns, height, gap }, setLayout] = useState({ columns: 1, height: 0, gap: 0 });
  const [position] = useState(() => {
    const saved = readPageMetadata<Position | null>("/ai/knowledge", "grid", null);
    return { filter, search, offset: saved?.filter === filter && saved.search === search ? saved.offset : 0 };
  });
  usePageMetadata("/ai/knowledge", "grid", position);

  // Measure a real card in the CSS auto-fill grid, including its border and the grid gap.
  useLayoutEffect(() => {
    const node = grid.current!;
    function measure() {
      const style = getComputedStyle(node);
      const height = node.firstElementChild?.getBoundingClientRect().height;
      if (!height) return;
      const columns = style.gridTemplateColumns.split(" ").length;
      const gap = parseFloat(style.rowGap);
      setLayout(old => old.columns === columns && old.height === height && old.gap === gap ? old : { columns, height, gap });
    }
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  const virtual = useVirtualizer({
    count: Math.ceil(bases.length / columns),
    getScrollElement: () => viewport.current,
    estimateSize: () => height,
    gap, overscan: 1, enabled: height > 0,
    initialOffset: position.offset,
  });
  useLayoutEffect(() => { virtual.measure(); }, [virtual, columns, height, gap]);
  const rows = virtual.getVirtualItems();
  const first = rows[0];
  const last = rows.at(-1);
  const visible = first && last ? bases.slice(first.index * columns, (last.index + 1) * columns) : bases.slice(0, 1);
  return <div className="knowledge-card-scroll ui-list-scroll" ref={viewport}
    onScroll={event => { position.offset = event.currentTarget.scrollTop; }}>
    <div className="knowledge-grid" ref={grid}
      style={{ paddingTop: first?.start ?? 0, paddingBottom: last ? virtual.getTotalSize() - last.end : 0 }}>
      {visible.map(children)}
    </div>
  </div>;
}
