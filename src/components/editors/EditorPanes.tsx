import { Columns2, Rows2 } from "lucide-react";
import { useState, type ReactNode } from "react";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../ui/Resizable";

type Direction = "horizontal" | "vertical";
type Pair = { direction: Direction; first: string; second: string; focused: string };

// Selecting a third tab replaces the focused pane. Focusing the other visible
// tab never swaps the panes or mounts another writable copy of its document.
export function reconcilePanes(pair: Pair, keys: string[], active: string): Pair {
  let { first, second } = pair;
  if (!keys.includes(first)) first = "";
  if (!keys.includes(second)) second = "";
  if (active !== first && active !== second) {
    if (!first || (second && pair.focused === first)) first = active;
    else second = active;
  }
  const other = keys.find(key => key !== active) ?? "";
  return { direction: pair.direction, first: first || other, second: second || other, focused: active };
}

export function useEditorPanes(keys: string[], active: string, select: (key: string) => void) {
  const [pair, setPair] = useState<Pair | null>(null);
  const current = pair && active ? reconcilePanes(pair, keys, active) : null;
  if (pair && (!current || current.first !== pair.first || current.second !== pair.second || current.focused !== pair.focused)) {
    setPair(current);
  }
  const toggle = (direction: Direction) => {
    if (current?.direction === direction) setPair(null);
    else setPair({ first: active, second: "", focused: active, ...current, direction });
  };
  const actions = (["horizontal", "vertical"] as const).map(direction => {
    const Icon = direction === "horizontal" ? Columns2 : Rows2;
    const label = current?.direction === direction ? "合并窗格" : direction === "horizontal" ? "左右拆分" : "上下拆分";
    return <button key={direction} type="button" className="icon-button" title={label} aria-label={label}
      aria-pressed={current?.direction === direction} disabled={!active} onClick={() => toggle(direction)}>
      <Icon size={16} aria-hidden="true" />
    </button>;
  });
  function render(content: (key: string) => ReactNode) {
    function pane(key: string) {
      return <div className="editor-pane" data-focused={active === key}
        onPointerDownCapture={() => key && active !== key && select(key)}
        onFocusCapture={() => key && active !== key && select(key)}>
        {key ? content(key) : <span className="editor-pane__empty">打开另一个标签以并排编辑</span>}
      </div>;
    }
    return current ? <ResizablePanelGroup className="editor-panes" orientation={current.direction}>
      <ResizablePanel minSize="10%">{pane(current.first)}</ResizablePanel>
      <ResizableHandle className="editor-panes__divider" />
      <ResizablePanel minSize="10%">{pane(current.second)}</ResizablePanel>
    </ResizablePanelGroup> : pane(active);
  }
  return { actions, render };
}
