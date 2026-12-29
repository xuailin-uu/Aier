import { ChevronRight, Pencil, Pin, PinOff, Plus, Trash2 } from "lucide-react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useMemo, useRef, useState } from "react";
import { ConfirmDialog, DropdownMenu, DropdownMenuContent, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuTrigger, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../../components/ui";
import { SearchField } from "../../../components/ui/SearchField";
import type { TeamNoteEdit } from "../../../lib/ipc/bindings";
import { Editor, type TeamControls } from "./TeamDirectory";
import type { TeamNote, TeamRoom } from "./team-api";
import "./team-notes.css";

const tags = ["重要决策", "群组背景", "项目目标", "用户偏好", "技术约定", "项目事实", "任务总结", "遗留事项", "成员分工", "用户决定", "偏好", "约定", "风险", "待办", "建议", "推测", "其他"];
type Props = TeamControls & {
  room: TeamRoom;
  onMessage: (id: string) => void;
  onTask: (id: string) => void;
};

function editOf(room: TeamRoom, note?: TeamNote): TeamNoteEdit {
  const current = note?.history.at(-1);
  return { id: note?.id ?? crypto.randomUUID(), roomId: room.id, generation: room.generation,
    text: current?.text ?? "", tag: current?.tag ?? "重要决策", pinned: current?.pinned ?? false, version: current?.version ?? 0,
    sourceId: note?.sourceId ?? null, delete: false };
}

type Revision = TeamNote["history"][number];

export function restoreNote(note: TeamNote, revision: Revision): TeamNoteEdit {
  return {
    id: note.id, roomId: note.roomId, generation: note.generation, sourceId: note.sourceId,
    version: note.history.at(-1)?.version ?? 0, delete: false,
    text: revision.text, tag: revision.tag, pinned: revision.pinned,
  };
}

export function roomNotes(notes: TeamNote[], room: TeamRoom, query: string, category: string) {
  const scoped = notes.filter(n => n.roomId === room.id && n.generation === room.generation);
  const retired = new Set(scoped.flatMap(n => n.retiredSources ?? []));
  const needle = query.toLocaleLowerCase().trim();
  return scoped.flatMap(note => {
    const current = note.history.at(-1);
    if (!current || note.deleted || (category && category !== current.tag)) return [];
    if (current.conflictWith == null && !current.manual && note.sourceId && retired.has(note.sourceId)) return [];
    const base = current.conflictWith == null ? undefined : note.history.find(r => r.version === current.conflictWith);
    return [current.tag, current.text, base?.text].some(t => t?.toLocaleLowerCase().includes(needle)) ? [{ note, current }] : [];
  }).sort((a, b) => Number(b.current.pinned) - Number(a.current.pinned) || b.current.createdAt.localeCompare(a.current.createdAt));
}

export function NoteContent({ note, pending, onMessage, onTask, save }: Pick<Props, "pending" | "onMessage" | "onTask"> & {
  note: TeamNote; save: (value: TeamNoteEdit) => Promise<void>;
}) {
  const current = note.history.at(-1);
  if (note.deleted || !current) return null;
  const source = (revision: Revision, label: string) => {
    const id = revision.sourceId ?? (revision === current ? note.sourceId : null);
    if (!id) return <small>{revision.manual ? "手动录入" : "未记录来源"}</small>;
    return <button className="team-link" type="button" onClick={() => onMessage(id)}>{label}<ChevronRight size={13} /></button>;
  };
  const restore = (revision: Revision, label: string) => <button className="team-link" type="button" disabled={pending}
    onClick={() => void save(restoreNote(note, revision)).catch(() => {})}>{label}</button>;
  if (current.conflictWith != null) {
    const base = note.history.find(r => r.version === current.conflictWith);
    if (!base) return <p role="alert">原决定已失效，这条记忆已暂停使用。</p>;
    return <>
      <p role="status">决定有冲突。选择前，两版都暂停使用。</p>
      {[base, current].map(version => {
        const label = version === base ? "原决定" : "新决定";
        return <section key={version.version} aria-label={label}>
          <small>{label} · 版本 {version.version} · {new Date(version.createdAt).toLocaleString("zh-CN")}</small>
          <p>{version.text}</p>
          <div className="team-row">
            {source(version, label + "来源")}
            {restore(version, version === base ? "保留原决定" : "采用新决定")}
          </div>
        </section>;
      })}
    </>;
  }
  return <>
    <p>{current.text}</p>
    {note.taskId ? <button className="team-link" onClick={() => note.taskId && onTask(note.taskId)}>来源 · 任务记录<ChevronRight size={13} /></button> :
      source(current, "来源 · 群消息")}
    {note.history.length > 1 && <details className="team-related">
      <summary><ChevronRight size={14} />历史版本 · {note.history.length - 1}</summary>
      {note.history.slice(0, -1).reverse().map(version => <div key={version.version}>
        <small>版本 {version.version} · {new Date(version.createdAt).toLocaleString("zh-CN")}</small>
        <p>{version.text}</p>
        <div className="team-row">{source(version, "查看来源")}{restore(version, "恢复此版本")}</div>
      </div>)}
    </details>}
  </>;
}

export function TeamNotes(props: Props) {
  const { data, room } = props;
  if (!data.rooms.some(r => r.id === room.id && r.generation === room.generation && r.projectId === room.projectId)) return null;
  return <RoomNotes key={JSON.stringify([room.id, room.generation, room.projectId])} {...props} />;
}

function RoomNotes({ data, room, act, pending, onMessage, onTask }: Props) {
  const [edit, setEdit] = useState<TeamNoteEdit>();
  const [removing, remove] = useState<TeamNoteEdit>();
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("");
  const scroll = useRef<HTMLDivElement>(null);
  const entries = useMemo(() => roomNotes(data.notes, room, query, category), [data.notes, room, query, category]);
  const list = useVirtualizer({
    count: entries.length, getScrollElement: () => scroll.current, estimateSize: () => 145,
    getItemKey: i => entries[i]!.note.id, overscan: 3,
  });
  const save = (value: TeamNoteEdit) => act({ kind: "note", edit: value });
  const latest = (value: TeamNoteEdit) => data.notes.find(n => n.id === value.id && !n.deleted &&
    n.roomId === room.id && n.generation === room.generation)?.history.at(-1);
  const editing = edit?.version ? latest(edit) : undefined;
  const conflict = !!edit?.version && editing?.version !== edit.version;
  return <>
    <div className="team-row team-note-head">
      <SearchField aria-label="搜索群组记忆" placeholder="搜索群组记忆" value={query} onValueChange={setQuery} />
      <DropdownMenu>
        <DropdownMenuTrigger className="team-link" title="按分类筛选">{category || "全部分类"}</DropdownMenuTrigger>
        <DropdownMenuContent align="end"><DropdownMenuRadioGroup value={category} onValueChange={setCategory}>
          {["", ...tags].map(tag => <DropdownMenuRadioItem value={tag} key={tag}>{tag || "全部分类"}</DropdownMenuRadioItem>)}
        </DropdownMenuRadioGroup></DropdownMenuContent>
      </DropdownMenu>
      <button className="icon-button" title="新增记忆" aria-label="新增记忆" onClick={() => setEdit(editOf(room))}><Plus size={16} /></button>
    </div>
    <div className="team-scroll team-notes" ref={scroll}>
      {!entries.length && <p className="team-empty">{query || category ? "没有匹配的记忆" : "暂无群组记忆"}</p>}
      <div style={{ position: "relative", height: list.getTotalSize() }}>
        {list.getVirtualItems().map(row => {
          const { note, current } = entries[row.index]!;
          const value = editOf(room, note);
          const label = current.pinned ? "取消固定" : "固定记忆";
          return <article key={row.key} className="team-note" data-index={row.index} ref={list.measureElement}
            style={{ transform: "translateY(" + row.start + "px)" }}>
            <header className="team-row">
              <small className="team-grow">{current.tag}</small>
              {current.conflictWith == null && <>
                <button type="button" className="icon-button" aria-label={label} title={label} aria-pressed={current.pinned} disabled={pending}
                  onClick={() => void save({ ...value, pinned: !current.pinned }).catch(() => {})}>{current.pinned ? <PinOff size={15} /> : <Pin size={15} />}</button>
                <button type="button" className="icon-button button--edit" aria-label="编辑记忆" title="编辑记忆" onClick={() => setEdit(value)}><Pencil size={15} /></button>
              </>}
              <button type="button" className="icon-button button--delete" aria-label="删除记忆" title="删除记忆" onClick={() => remove(value)}><Trash2 size={15} /></button>
            </header>
            <NoteContent note={note} pending={pending} onMessage={onMessage} onTask={onTask} save={save} />
          </article>;
        })}
      </div>
    </div>
    {edit && (!edit.version || editing) && <Editor title={edit.version ? "编辑记忆" : "新增记忆"} pending={pending} valid={!!edit.text.trim() && !conflict}
      onClose={() => setEdit(undefined)} onSave={() => save(edit)}>
      <label className="field-label">分类
        <Select value={edit.tag} onValueChange={tag => setEdit({ ...edit, tag })}>
          <SelectTrigger aria-label="分类"><SelectValue /></SelectTrigger>
          <SelectContent>{tags.map(tag => <SelectItem key={tag} value={tag}>{tag}</SelectItem>)}</SelectContent>
        </Select>
      </label>
      <label className="field-label">记忆内容<textarea required rows={5} value={edit.text} onChange={e => setEdit({ ...edit, text: e.target.value })} /></label>
      {conflict && <p role="alert" className="field-error">这条记忆已在另一视图更改。
        {editing?.conflictWith == null && <button type="button" className="team-link" onClick={() => setEdit({ ...editOf(room), text: edit.text, tag: edit.tag })}>将草稿另存为新记忆</button>}</p>}
    </Editor>}
    <ConfirmDialog open={!!removing && latest(removing)?.version === removing.version} title="删除记忆" description="将同时移除这条记忆的历史版本，后续群聊不再引用。" pending={pending}
      onOpenChange={open => { if (!open) remove(undefined); }}
      onConfirm={async () => { if (removing) { await save({ ...removing, delete: true }); remove(undefined); } }} />
  </>;
}
