import type { TerminalSplit, TerminalTabSnapshot } from "../../lib/ipc/bindings";

type Box = { x: number; y: number; w: number; h: number };

export function splitsFor(tab: TerminalTabSnapshot): TerminalSplit[] {
  if (tab.splits) return tab.splits;
  const [first, second] = tab.panes;
  return first && second
    ? [{ sourceId: first.id, paneId: second.id, down: false, ratio: tab.splitRatio }]
    : [];
}

// Keep the DOM flat. Changing a pane's React parent would restart its PTY.
export function paneLayout(tab: TerminalTabSnapshot) {
  const boxes = new Map<string, Box>();
  const splits = splitsFor(tab);
  const root = splits[0]?.sourceId ?? tab.panes[0]!.id;
  boxes.set(root, { x: 0, y: 0, w: 100, h: 100 });
  const dividers = splits.map(split => {
    const { sourceId, paneId, down, ratio } = split;
    const box = boxes.get(sourceId)!;
    const { x, y, w, h } = box;
    const size = (down ? h : w) * ratio / 100;
    boxes.set(sourceId, down ? { ...box, h: size } : { ...box, w: size });
    boxes.set(paneId, down
      ? { ...box, y: y + size, h: h - size }
      : { ...box, x: x + size, w: w - size });
    return { ...split, box, size };
  });
  return { boxes, dividers };
}

export function removeSplit(tab: TerminalTabSnapshot, id: string) {
  const splits = splitsFor(tab);
  const removed = [...splits].reverse().find(s => s.sourceId === id || s.paneId === id);
  if (!removed) return splits;
  const sibling = removed.sourceId === id ? removed.paneId : removed.sourceId;
  return splits.filter(s => s !== removed).map(s => ({
    ...s,
    sourceId: s.sourceId === id ? sibling : s.sourceId,
    paneId: s.paneId === id ? sibling : s.paneId,
  }));
}
