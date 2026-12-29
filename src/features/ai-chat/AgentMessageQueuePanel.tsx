import { useEffect, useRef } from "react";
import { DragDropContext, DragHandle, useSortableDrag } from "../../components/ui/DragDrop";
import { SortableContext, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { Check, CornerDownRight, LoaderCircle, Pencil, Trash2, X } from "lucide-react";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { Table, TableBody, TableCell, TableRow } from "../../components/ui";
import { agentMessageQueue as queue, canSteerQueuedMessage, type QueuedMessage } from "./agent-message-queue";
import "./agent-message-queue.css";

function QueueRow({ item, activeModelConfigId }: { item: QueuedMessage; activeModelConfigId: string | null | undefined }) {
  const running = activeModelConfigId !== undefined;
  const waitsForNextTurn = activeModelConfigId !== undefined && !canSteerQueuedMessage(item, activeModelConfigId);
  const editing = item.draft !== undefined;
  const sending = item.status === "sending";
  const command = item.command;
  const prefix = command?.kind === "translation" ? "/翻译 "
    : command?.options.webSearchEnabled ? "/搜索 "
    : command?.options.generationKind === "imageGeneration" ? "/生图 " : "";
  const scope = item.knowledge?.scope;
  const library = scope?.kind === "all" ? "全部知识库 · " : scope ? `${scope.ids.length} 个知识库 · ` : "";
  const visibleContent = library + prefix + stripUserSkillPrefix(item.content);
  const skillPrefix = item.draft?.trimStart().startsWith("$user/") ? "$user/" : "";
  const sortable = useSortableDrag({
    id: item.id,
    disabled: editing || sending,
    preview: { label: visibleContent.slice(0, 256) },
  });
  const valid = item.draft !== undefined && queue.canStoreContent(item.draft, item.id);
  const save = () => {
    if (valid && item.draft !== undefined) queue.update(item.id, { content: item.draft.trim(), draft: undefined });
  };
  const cancel = () => queue.update(item.id, { draft: undefined });
  const edit = () => queue.update(item.id, { draft: item.content });
  return <TableRow className="drag-owner" ref={sortable.setNodeRef} style={sortable.style}
    data-drag-source={sortable.dragSource} data-editing={editing || undefined}>
    <TableCell className="agent-queue__handle">
      <DragHandle ref={sortable.setActivatorNodeRef} disabled={editing || sending}
        {...sortable.attributes} {...sortable.listeners} aria-label="调整消息顺序" title="拖动排序，或按空格后使用方向键" />
    </TableCell>
    <TableCell>
      {editing
        ? <textarea aria-label="编辑排队消息" rows={1} autoFocus value={stripUserSkillPrefix(item.draft ?? "")}
            onChange={event => queue.update(item.id, { draft: event.target.value ? skillPrefix + event.target.value : "" })}
            onKeyDown={event => {
              if (event.nativeEvent.isComposing) return;
              if (event.key === "Escape") { event.preventDefault(); cancel(); }
              if (event.key === "Enter" && !event.shiftKey) { event.preventDefault(); save(); }
            }} />
        : <button type="button" className="agent-queue__text" disabled={sending} onClick={edit} title={visibleContent}>{visibleContent}</button>}
    </TableCell>
    <TableCell className="agent-queue__actions">
      {editing ? <>
        <button type="button" className="icon-button" aria-label="保存消息" title="保存消息" disabled={!valid} onClick={save}><Check size={15} /></button>
        <button type="button" className="icon-button" aria-label="取消编辑" title="取消编辑" onClick={cancel}><X size={15} /></button>
      </> : sending ? <LoaderCircle size={14} className="is-spinning" aria-label="正在发送" /> : <>
        <button type="button" className="icon-button agent-queue__send" aria-label="立即发送这条消息" title={waitsForNextTurn ? "当前任务结束后发送此消息" : "立即发送这条消息"}
          disabled={waitsForNextTurn}
          onClick={() => queue.update(item.id, { immediate: true, status: "waiting" })}><CornerDownRight size={14} />{running ? "引导" : "发送"}</button>
        <button type="button" className="icon-button" aria-label="编辑消息" title="编辑消息" onClick={edit}><Pencil size={14} /></button>
        <button type="button" className="icon-button" aria-label="移除消息" title="移除消息"
          onClick={() => queue.remove(item.id)}><Trash2 size={14} /></button>
      </>}
    </TableCell>
  </TableRow>;
}

export function AgentMessageQueuePanel({ items, activeModelConfigId }: {
  items: QueuedMessage[];
  activeModelConfigId: string | null | undefined;
}) {
  const dragging = useRef<string | null>(null);
  function finishDrag() {
    if (dragging.current) queue.update(dragging.current, { dragging: false });
    dragging.current = null;
  }
  useEffect(() => finishDrag, []);
  return <section className="agent-queue" aria-label="待发送消息">
    <DragDropContext
      accessibility={{ screenReaderInstructions: { draggable: "按空格开始排序，用上下方向键移动，按空格确认，按 Escape 取消。" },
        announcements: {
          onDragStart: () => "已开始调整消息顺序",
          onDragOver: ({ over }) => over ? "第 " + (items.findIndex(item => item.id === over.id) + 1) + " 位" : undefined,
          onDragEnd: () => "已完成排序",
          onDragCancel: () => "已取消排序",
        } }}
      onDragStart={({ active }) => {
      dragging.current = String(active.id);
      queue.update(dragging.current, { dragging: true });
    }} onDragCancel={finishDrag} onDragEnd={({ active, over }) => {
      if (over) queue.reorder(String(active.id), String(over.id));
      finishDrag();
    }}>
      <SortableContext items={items.map(item => item.id)} strategy={verticalListSortingStrategy}>
        <Table aria-label="消息队列"><TableBody>{items.map(item => <QueueRow key={item.id} item={item} activeModelConfigId={activeModelConfigId} />)}</TableBody></Table>
      </SortableContext>
    </DragDropContext>
    {items.some(item => item.status === "held") && <small role="status">队列已保留，可选择消息立即发送。</small>}
  </section>;
}
