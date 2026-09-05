type LayoutDragEndListener = () => void;

let activeDrags = 0;
const endListeners = new Set<LayoutDragEndListener>();

/**
 * Reflowing an xterm buffer per pointer move makes the PTY repaint and the
 * scrollback recorder re-emit lines it already stored, so embedded surfaces
 * defer their refit until the drag ends.
 */
export function beginLayoutDrag(): () => void {
  activeDrags += 1;
  let released = false;
  return () => {
    if (released) return;
    released = true;
    activeDrags -= 1;
    if (activeDrags > 0) return;
    for (const listener of endListeners) listener();
  };
}

export function isLayoutDragActive(): boolean {
  return activeDrags > 0;
}

export function onLayoutDragEnd(listener: LayoutDragEndListener): () => void {
  endListeners.add(listener);
  return () => {
    endListeners.delete(listener);
  };
}
