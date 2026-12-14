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

type LayoutDragHandlers = {
  onMove?: (event: PointerEvent) => void;
  onFinish?: (event?: PointerEvent) => void;
  onCancel?: () => void;
};

export function trackLayoutDrag(
  target: HTMLElement,
  pointerId: number,
  { onMove, onFinish, onCancel }: LayoutDragHandlers = {},
): () => void {
  const view = target.ownerDocument.defaultView ?? window;
  const releaseDrag = beginLayoutDrag();
  let disposed = false;

  const dispose = () => {
    if (disposed) return;
    disposed = true;
    if (onMove) view.removeEventListener("pointermove", move);
    view.removeEventListener("pointerup", finish);
    view.removeEventListener("pointercancel", cancel);
    view.removeEventListener("blur", blur);
    target.removeEventListener("lostpointercapture", cancel);
    delete target.dataset.layoutResizing;
    if (target.hasPointerCapture(pointerId)) target.releasePointerCapture(pointerId);
    releaseDrag();
  };
  const end = (callback: () => void) => {
    try {
      callback();
    } finally {
      dispose();
    }
  };
  const move = (event: PointerEvent) => {
    if (event.pointerId === pointerId) onMove?.(event);
  };
  const finish = (event: PointerEvent) => {
    if (event.pointerId === pointerId) end(() => onFinish?.(event));
  };
  const cancel = (event: PointerEvent) => {
    if (event.pointerId === pointerId) end(() => onCancel?.());
  };
  const blur = () => end(() => onFinish?.());

  target.dataset.layoutResizing = "true";
  // Capture on pointerdown so an adjacent embedded surface can't swallow the first move.
  try {
    target.setPointerCapture(pointerId);
  } catch (error) {
    if (!(error instanceof DOMException) || error.name !== "NotFoundError") {
      dispose();
      throw error;
    }
  }
  if (onMove) view.addEventListener("pointermove", move);
  view.addEventListener("pointerup", finish);
  view.addEventListener("pointercancel", cancel);
  view.addEventListener("blur", blur);
  target.addEventListener("lostpointercapture", cancel);

  return dispose;
}
