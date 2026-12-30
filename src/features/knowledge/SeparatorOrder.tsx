import { arrayMove, SortableContext, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { DragDropContext, DragHandle, useSortableDrag } from "../../components/ui/DragDrop";
import { knowledgeSeparators } from "./knowledge-settings";

function SeparatorRow({ value, disabled, onRemove }: { value: string; disabled: boolean; onRemove: () => void }) {
  const label = knowledgeSeparators.find(entry => entry.value === value)?.label ?? value;
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, style, dragSource } = useSortableDrag({
    id: value, disabled, preview: { label },
  });
  return <div className="knowledge-separator drag-owner" ref={setNodeRef} style={style} data-drag-source={dragSource}>
    <DragHandle ref={setActivatorNodeRef} aria-label={`调整${label}的顺序`} title="拖动排序，或按空格后使用方向键" disabled={disabled} {...attributes} {...listeners} />
    <label><input type="checkbox" checked onChange={onRemove} />{label}</label>
  </div>;
}

export function SeparatorOrder({ values, disabled, onChange }: { values: string[]; disabled: boolean; onChange: (values: string[]) => void }) {
  return <div className="knowledge-separators">
    <DragDropContext onDragEnd={({ active, over }) => {
      if (disabled || !over || active.id === over.id) return;
      const from = values.indexOf(String(active.id));
      const to = values.indexOf(String(over.id));
      if (from >= 0 && to >= 0) onChange(arrayMove(values, from, to));
    }}>
      <SortableContext items={values} strategy={verticalListSortingStrategy}>
        {values.map(value => <SeparatorRow key={value} value={value} disabled={disabled}
          onRemove={() => onChange(values.filter(entry => entry !== value))} />)}
      </SortableContext>
    </DragDropContext>
    {knowledgeSeparators.filter(entry => !values.includes(entry.value)).map(entry =>
      <label className="knowledge-separator" key={entry.value}>
        <input type="checkbox" checked={false} onChange={() => onChange([...values, entry.value])} />{entry.label}
      </label>)}
  </div>;
}
