import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import type { EntryRow, Selection } from "./entry-selection";

type Box = { left: number; top: number; width: number; height: number };
type Drag = { box: Box; selection: Selection };

export function useEntryMarquee(
  rows: EntryRow[],
  rowHeight: number | null,
  current: Selection,
  commit: (selection: Selection) => void,
) {
  const [drag, setDrag] = useState<Drag | null>(null);
  const stop = useRef<(() => void) | null>(null);
  const suppressClick = useRef(false);
  useEffect(() => () => stop.current?.(), [rowHeight]);
  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    suppressClick.current = false;
    if (event.button !== 0 || !event.isPrimary || event.pointerType === "touch" || !rows.length) return;
    const pane = event.currentTarget;
    const target = event.target as HTMLElement;
    if (!pane.contains(target) || target.closest("button:not([data-file-index])") || target.closest("[role=menu]"))
      return;
    const bounds = pane.getBoundingClientRect();
    const { clientX: startX, clientY: startY } = event;
    const x = startX - bounds.left;
    const y = startY - bounds.top + pane.scrollTop;
    if (x >= pane.clientWidth) return;
    stop.current?.();
    const id = event.pointerId;
    const base = event.ctrlKey || event.metaKey || event.shiftKey ? current.entries : [];
    const grid = rowHeight
      ? []
      : Array.from(pane.querySelectorAll<HTMLElement>("[data-file-index]"), (item) => {
          const rect = item.getBoundingClientRect();
          return {
            index: Number(item.dataset.fileIndex),
            left: rect.left - bounds.left,
            right: rect.right - bounds.left,
            top: rect.top - bounds.top + pane.scrollTop,
            bottom: rect.bottom - bounds.top + pane.scrollTop,
          };
        });
    let point = { x: startX, y: startY };
    let result: Selection | null = null;
    let frame = 0;
    const update = () => {
      frame = 0;
      const dx = Math.max(0, Math.min(pane.clientWidth, point.x - bounds.left));
      const dy = Math.max(0, Math.min(pane.clientHeight, point.y - bounds.top));
      const end = dy + pane.scrollTop;
      const left = Math.min(x, dx),
        right = Math.max(x, dx);
      const top = Math.min(y, end),
        bottom = Math.max(y, end);
      const selected = new Map(base.map((item) => [item.entryRef, item]));
      const include = (index: number) => {
        const row = rows[index];
        if (row && "entry" in row) selected.set(row.entry.entryRef, row.entry);
      };
      if (rowHeight) {
        const last = Math.min(rows.length - 1, Math.floor(bottom / rowHeight));
        for (let index = Math.floor(top / rowHeight); index <= last; index++) include(index);
      } else {
        for (const cell of grid) {
          if (cell.left <= right && cell.right >= left && cell.top <= bottom && cell.bottom >= top) include(cell.index);
        }
      }
      const entries = [...selected.values()];
      result = { entries, anchor: entries[0]?.entryRef ?? null };
      setDrag({ box: { left, top, width: right - left, height: bottom - top }, selection: result });
      const scroll = dy < 24 ? -12 : dy > pane.clientHeight - 24 ? 12 : 0;
      const before = pane.scrollTop;
      if (scroll) pane.scrollTop += scroll;
      if (before !== pane.scrollTop) frame = requestAnimationFrame(update);
    };
    const move = (e: PointerEvent) => {
      if (e.pointerId !== id) return;
      point = { x: e.clientX, y: e.clientY };
      if (!suppressClick.current && Math.hypot(point.x - startX, point.y - startY) < 4) return;
      suppressClick.current = true;
      if (!frame) frame = requestAnimationFrame(update);
    };
    const cancel = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("blur", cancel);
      window.removeEventListener("keydown", key);
      cancelAnimationFrame(frame);
      stop.current = null;
      setDrag(null);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") cancel();
    };
    const finish = (e: PointerEvent) => {
      if (e.pointerId !== id) return;
      if (suppressClick.current) {
        point = { x: e.clientX, y: e.clientY };
        cancelAnimationFrame(frame);
        update();
        if (result) {
          pane.focus({ preventScroll: true });
          commit(result);
        }
      }
      cancel();
    };
    stop.current = cancel;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("blur", cancel);
    window.addEventListener("keydown", key);
  };
  return { drag, onPointerDown, suppressClick };
}
