import {
  closestCenter,
  DndContext,
  DragOverlay,
  KeyboardSensor,
  PointerSensor,
  useDndMonitor,
  useDraggable,
  useSensor,
  useSensors,
  type DndContextProps,
} from "@dnd-kit/core";
import { sortableKeyboardCoordinates, useSortable } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { GripVertical } from "lucide-react";
import { useState, type ComponentPropsWithRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { dragActivationDistance } from "../../lib/drag-input";

const pointerOptions = { activationConstraint: { distance: dragActivationDistance } };
const keyboardOptions = { coordinateGetter: sortableKeyboardCoordinates };
const keyboardInstructions = {
  screenReaderInstructions: { draggable: "按空格开始拖动，用方向键移动，按空格放下，按 Escape 取消。" },
};

type DragPreviewData = { label: string; icon?: ReactNode };

export function DragHandle(props: Omit<ComponentPropsWithRef<"button">, "className" | "children" | "type">) {
  return (
    <button type="button" className="icon-button drag-handle" {...props}>
      <GripVertical size={16} aria-hidden="true" />
    </button>
  );
}

export function DragDropContext({
  children,
  keyboard = true,
  collisionDetection = closestCenter,
  accessibility = keyboard ? keyboardInstructions : undefined,
  ...props
}: Omit<DndContextProps, "sensors"> & { keyboard?: boolean }) {
  const pointer = useSensor(PointerSensor, pointerOptions);
  const keys = useSensor(KeyboardSensor, keyboardOptions);
  const sensors = useSensors(pointer, keyboard ? keys : undefined);

  return <DndContext {...props} sensors={sensors} collisionDetection={collisionDetection}
    {...(accessibility && { accessibility })}>
    {children}
    <DragPreview />
  </DndContext>;
}

function DragPreview() {
  const [preview, setPreview] = useState<DragPreviewData | null>(null);
  useDndMonitor({
    onDragStart({ active }) {
      // Keep the preview when a virtualized source scrolls out of the rendered list.
      setPreview((active.data.current?.preview as DragPreviewData | undefined) ?? null);
    },
    onDragEnd: () => setPreview(null),
    onDragCancel: () => setPreview(null),
  });

  if (typeof document === "undefined") return null;
  return createPortal(
    <DragOverlay dropAnimation={null} style={{ zIndex: "var(--z-popover)", pointerEvents: "none" }}>
      {preview && <div className="drag-preview" data-slot="drag-preview" aria-hidden="true">
        {preview.icon}<span>{preview.label}</span>
      </div>}
    </DragOverlay>,
    document.body,
  );
}

export function useSortableDrag({ preview, data, ...options }:
  Parameters<typeof useSortable>[0] & { preview: DragPreviewData }) {
  const sortable = useSortable({ ...options, data: { ...data, preview } });
  return {
    ...sortable,
    dragSource: sortable.isDragging ? "placeholder" : undefined,
    style: { transform: CSS.Transform.toString(sortable.transform), transition: sortable.transition },
  };
}

export function useDraggableItem({ preview, data, ...options }:
  Parameters<typeof useDraggable>[0] & { preview: DragPreviewData }) {
  const draggable = useDraggable({ ...options, data: { ...data, preview } });
  return { ...draggable, dragSource: draggable.isDragging ? "placeholder" : undefined };
}
