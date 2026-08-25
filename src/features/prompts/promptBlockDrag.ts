type PointerDragEventType = "dragstart" | "dragenter" | "dragover" | "drop" | "dragend";

type PointerDragBridgeOptions = {
  control: HTMLElement;
  createDataTransfer?: () => DataTransfer;
  createDragEvent?: (
    type: PointerDragEventType,
    event: PointerEvent,
    dataTransfer: DataTransfer,
  ) => DragEvent;
  editor: HTMLElement;
  isDisabled: () => boolean;
  isDragging: () => boolean;
  threshold?: number;
};

type PointerDragState = {
  dataTransfer: DataTransfer | null;
  dragging: boolean;
  pointerId: number;
  startX: number;
  startY: number;
};

function defaultDragEvent(
  type: PointerDragEventType,
  event: PointerEvent,
  dataTransfer: DataTransfer,
) {
  return new DragEvent(type, {
    bubbles: true,
    buttons: type === "drop" || type === "dragend" ? 0 : 1,
    cancelable: true,
    clientX: event.clientX,
    clientY: event.clientY,
    dataTransfer,
  });
}

export function bindPointerDragBridge({
  control,
  createDataTransfer = () => new DataTransfer(),
  createDragEvent = defaultDragEvent,
  editor,
  isDisabled,
  isDragging,
  threshold = 4,
}: PointerDragBridgeOptions): () => void {
  let pointerState: PointerDragState | null = null;

  const releasePointer = (pointerId: number) => {
    if (control.hasPointerCapture(pointerId)) {
      control.releasePointerCapture(pointerId);
    }
  };

  const finishPointerDrag = (event: PointerEvent, drop: boolean) => {
    const current = pointerState;
    if (!current || current.pointerId !== event.pointerId) return;

    if (current.dragging && current.dataTransfer) {
      event.preventDefault();
      const editorRect = editor.getBoundingClientRect();
      const insideEditor = event.clientX >= editorRect.left
        && event.clientX <= editorRect.right
        && event.clientY >= editorRect.top
        && event.clientY <= editorRect.bottom;
      if (drop && insideEditor) {
        editor.dispatchEvent(createDragEvent("drop", event, current.dataTransfer));
      }
      control.dispatchEvent(createDragEvent("dragend", event, current.dataTransfer));
    }

    releasePointer(current.pointerId);
    pointerState = null;
  };

  const handlePointerDown = (event: PointerEvent) => {
    if (event.button !== 0 || isDisabled()) return;
    pointerState = {
      dataTransfer: null,
      dragging: false,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
    };
    control.setPointerCapture(event.pointerId);
  };

  const handlePointerMove = (event: PointerEvent) => {
    const current = pointerState;
    if (!current || current.pointerId !== event.pointerId) return;

    if (!current.dragging) {
      const distance = Math.hypot(
        event.clientX - current.startX,
        event.clientY - current.startY,
      );
      if (distance < threshold) return;

      const dataTransfer = createDataTransfer();
      control.dispatchEvent(createDragEvent("dragstart", event, dataTransfer));
      if (!isDragging()) {
        releasePointer(current.pointerId);
        pointerState = null;
        return;
      }
      dataTransfer.dropEffect = "move";
      current.dataTransfer = dataTransfer;
      current.dragging = true;
      editor.dispatchEvent(createDragEvent("dragenter", event, dataTransfer));
    }

    if (!current.dataTransfer) return;
    event.preventDefault();
    editor.dispatchEvent(createDragEvent("dragover", event, current.dataTransfer));
  };

  const handlePointerUp = (event: PointerEvent) => finishPointerDrag(event, true);
  const handlePointerCancel = (event: PointerEvent) => finishPointerDrag(event, false);

  control.addEventListener("pointerdown", handlePointerDown);
  control.addEventListener("pointermove", handlePointerMove);
  control.addEventListener("pointerup", handlePointerUp);
  control.addEventListener("pointercancel", handlePointerCancel);

  return () => {
    const current = pointerState;
    if (current) releasePointer(current.pointerId);
    control.removeEventListener("pointerdown", handlePointerDown);
    control.removeEventListener("pointermove", handlePointerMove);
    control.removeEventListener("pointerup", handlePointerUp);
    control.removeEventListener("pointercancel", handlePointerCancel);
    pointerState = null;
  };
}
