import { ArrowUp, AtSign, FileText, LoaderCircle, Smile, X } from "lucide-react";
import { useEffect, useId, useImperativeHandle, useReducer, useRef, useState, type Ref } from "react";
import { Popover } from "radix-ui";
import { toast } from "sonner";

import { errorMessage } from "../../local-terminal/ipc";
import { useChatOwner } from "../chat-view";
import { memberLabel, Portrait, type TeamControls } from "./TeamDirectory";
import { TeamAttachmentMenu } from "./TeamFiles";
import { editMentions, markers, memberOption, mentionLabel, rosterLabel, removeMissing, validMentions } from "./team-mentions";
import { checkTeamFile, teamFileBelongsTo, teamFileId, uploadTeamFile } from "./team-files";
import type { TeamFile, TeamMember, TeamMessage, TeamRoom } from "./team-api";
import type { TeamDraft } from "./team-view";
import "./team-composer.css";

export type { TeamDraft } from "./team-view";
export type Outgoing = { id: string; text: string; files: TeamFile[]; failed: boolean };
export type TeamComposerHandle = { quote: (message: TeamMessage, file?: TeamFile) => void; insert: (file: TeamFile) => void };

type Props = TeamControls & {
  room: TeamRoom;
  messages: TeamMessage[];
  roster: TeamMember[];
  draft: TeamDraft;
  ref: Ref<TeamComposerHandle>;
  onPreview: (file: TeamFile) => void;
  onPick: (source: TeamFile["source"] | "all") => void;
  onSent: () => void;
  onOutbox: (message?: Outgoing) => void;
};

export { mentionLabel } from "./team-mentions";

export function TeamComposer({ room, roster, draft, messages, data, act, onPreview, onPick, onSent, onOutbox, ref }: Props) {
  const input = useRef<HTMLTextAreaElement>(null);
  const alive = useRef(true);
  const [sending, setSending] = useState(false);
  const sendingKey = useRef("");
  const [, refresh] = useReducer(n => n + 1, 0);
  const [mention, setMention] = useState<{ start: number; end: number; query: string }>();
  const [highlight, setHighlight] = useState(0);
  const listId = useId();
  const [drag, setDrag] = useState(false);
  const [uploads, setUploads] = useState<{ file: File; ratio: number; id: string; error?: string }[]>([]);
  const active = useRef(new Map<string, AbortController>());
  const queue = useRef(Promise.resolve());
  const transfer = useRef<(value: DataTransfer, paste?: boolean) => boolean>(() => false);
  useChatOwner(sending || uploads.length > 0);
  const fileIds = draft.fileIds ?? [];
  const quoted = messages.find(m => m.id === draft.quoteId);
  const fileOf = (id: string) => data.files.find(f => f.id === id && teamFileBelongsTo(room, f));
  const available = roster.filter(m => !draft.mentions.includes(m.id) && [room.showNames ? m.name : "", memberLabel(m)].some(text =>
    text.toLocaleLowerCase().includes(mention?.query.toLocaleLowerCase() ?? "")));
  const update = (patch: Partial<TeamDraft>) => {
    Object.assign(draft, patch, { id: crypto.randomUUID() });
    onOutbox();
    refresh();
  };
  const focus = (position?: number) => {
    const text = input.current;
    if (text) {
      text.focus({ preventScroll: true });
      if (position !== undefined) requestAnimationFrame(() => {
        if (text.isConnected) text.setSelectionRange(position, position);
      });
    }
  };
  const insertText = (value: string, begin?: number, end?: number, member?: TeamMember) => {
    const start = begin ?? input.current?.selectionStart ?? draft.text.length;
    const finish = end ?? input.current?.selectionEnd ?? start;
    const text = draft.text.slice(0, start) + value + draft.text.slice(finish);
    update(editMentions(draft, roster, text, start + value.length, member));
    setMention(undefined);
    focus(start + value.length);
  };
  const choose = (member: TeamMember) => insertText(mentionLabel(member, roster) + " ", mention?.start, mention?.end, member);
  const change = (text: string, end: number) => {
    const match = /@([^\s@]*)$/u.exec(text.slice(0, end));
    setMention(match ? { start: match.index, query: match[1] ?? "", end } : undefined);
    setHighlight(0);
    update(editMentions(draft, roster, text, end));
  };
  const attach = (file: TeamFile) => {
    if (!(draft.fileIds ?? []).includes(file.id)) update({ fileIds: [...draft.fileIds ?? [], file.id] });
    focus();
  };
  const insert = (file: TeamFile) => {
    void checkTeamFile(room, file).then(() => { if (alive.current) attach(file); }).catch(error => toast.warning(errorMessage(error)));
  };
  useImperativeHandle(ref, () => ({
    insert, quote(message, file) {
      update({ quoteId: message.id, quoteFileId: file?.id ?? null });
      focus();
    },
  }));
  const removeUpload = (id: string) => {
    active.current.get(id)?.abort();
    active.current.delete(id);
    setUploads(values => values.filter(u => u.id !== id));
  };
  const upload = (files: File[]) => {
    for (const file of files) {
      const id = crypto.randomUUID();
      const controller = new AbortController();
      active.current.set(id, controller);
      setUploads(values => [...values, { file, ratio: 0, id }]);
      queue.current = queue.current.then(async () => {
        if (controller.signal.aborted) return;
        try {
          const item = await uploadTeamFile(room, file, controller.signal, ratio => {
            if (alive.current) setUploads(values => values.map(u => u.id === id ? { ...u, ratio } : u));
          });
          if (alive.current && !controller.signal.aborted) { attach(item); removeUpload(id); }
        } catch (error) {
          if (controller.signal.aborted || !alive.current) return;
          const info = errorMessage(error);
          active.current.delete(id);
          setUploads(values => values.map(u => u.id === id ? { ...u, error: info } : u));
          toast.warning("未添加 " + file.name, { description: info });
        }
      });
    }
  };
  transfer.current = (value, paste) => {
    const id = teamFileId(value);
    if (id) {
      const file = fileOf(id);
      if (file) insert(file); else toast.warning("文件不在当前群组或版本已失效");
      return true;
    }
    if (value.files.length > 0) { upload(Array.from(value.files)); return true; }
    return !paste;
  };
  useEffect(() => {
    alive.current = true;
    const root = input.current?.closest<HTMLElement>(".team-chat");
    const handles = active.current;
    const over = (event: DragEvent) => {
      const dt = event.dataTransfer;
      if (!dt || !dt.types.some(t => t === "Files" || t === "application/x-team-file")) return;
      event.preventDefault();
      dt.dropEffect = "copy";
      setDrag(true);
    };
    const leave = (event: DragEvent) => {
      if (!(event.relatedTarget instanceof Node && root?.contains(event.relatedTarget))) setDrag(false);
    };
    const drop = (event: DragEvent) => {
      setDrag(false);
      if (event.dataTransfer && transfer.current(event.dataTransfer)) {
        event.preventDefault();
        event.stopPropagation();
      }
    };
    root?.addEventListener("dragover", over);
    root?.addEventListener("dragleave", leave);
    root?.addEventListener("drop", drop);
    return () => {
      alive.current = false;
      root?.removeEventListener("dragover", over);
      root?.removeEventListener("dragleave", leave);
      root?.removeEventListener("drop", drop);
      for (const controller of handles.values()) controller.abort();
      handles.clear();
    };
  }, []);
  const canSend = !sending && !uploads.length && !!(draft.text.trim() || fileIds.length || draft.materials.length);
  const send = async () => {
    if (!canSend || sendingKey.current) return;
    if (mention && available[highlight]) { choose(available[highlight]); return; }
    if (!validMentions(draft, roster)) {
      toast.warning("请从提及列表重新选择成员");
      return;
    }
    if (draft.quoteId && !quoted) { toast.warning("引用来源已失效，请取消或重新选择"); return; }
    if (fileIds.some(id => !fileOf(id))) { toast.warning("有文件已失效，请移除或重新选择"); return; }
    const { id, text, mentions, materials, quoteId, quoteFileId } = draft;
    const out = { id, text, files: fileIds.flatMap(key => fileOf(key) ?? []), failed: false };
    sendingKey.current = id;
    setSending(true);
    onOutbox(out);
    setMention(undefined);
    try {
      await act({ kind: "send", roomId: room.id, generation: room.generation, id, text, mentions, materials, fileIds,
        quoteId: quoteId ?? null, quoteFileId: quoteFileId ?? null });
      if (draft.id === id) Object.assign(draft, { id: crypto.randomUUID(), text: "", mentions: [], mentionStarts: [], materials: [], fileIds: [], quoteId: null, quoteFileId: null });
      if (alive.current) { onOutbox(); onSent(); focus(); }
    } catch {
      if (alive.current && draft.id === id) onOutbox({ ...out, failed: true });
    } finally {
      sendingKey.current = "";
      if (alive.current) setSending(false);
    }
  };
  useEffect(() => {
    if (!mention) return;
    const outside = (event: PointerEvent) => {
      if (!(event.target instanceof Element && event.target.closest(".team-composer") === input.current?.closest(".team-composer"))) setMention(undefined);
    };
    document.addEventListener("pointerdown", outside, true);
    return () => document.removeEventListener("pointerdown", outside, true);
  }, [mention]);
  const { missing } = markers(draft, roster);
  return <div className="team-composer" data-dragging={drag}>
    {mention && <div role="listbox" id={listId} className="team-mention team-scroll" aria-label="提及成员">
      {available.map((member, index) => <button type="button" role="option" id={listId + "-" + index} aria-selected={index === highlight}
        key={member.id} aria-label={memberOption(member, roster, room.showNames)} onPointerMove={() => setHighlight(index)} className="team-row" onClick={() => choose(member)}>
        <Portrait member={member} size={26} showName={room.showNames} />
        <b>{rosterLabel(member, roster)}</b>
        {room.showNames && <small>{member.name}</small>}
      </button>)}
      {!available.length && <small>没有匹配的成员</small>}
    </div>}
    {draft.quoteId && <div className="team-row team-quote">
      <span className="team-grow team-ellipsis">{quoted ? (quoted.author ? memberLabel(quoted.author) : "我") + "　" +
        (draft.quoteFileId ? fileOf(draft.quoteFileId)?.name ?? "文件已失效" : quoted.body || "附件") : "引用来源已失效"}</span>
      <button type="button" className="icon-button" aria-label="取消引用" title="取消引用" onClick={() => update({ quoteId: null, quoteFileId: null })}><X size={14} /></button>
    </div>}
    {!!missing.length && <button className="team-link" onClick={() => update(removeMissing(draft, roster))}>移除已失效的提及</button>}
    {(fileIds.length > 0 || uploads.length > 0 || draft.materials.length > 0) && <div className="team-chips team-scroll">
      {fileIds.map(id => {
        const file = fileOf(id);
        return <span key={id} className="team-row">
          <button className="team-row" onClick={() => file && onPreview(file)} disabled={!file}><FileText size={14} />
            <span className="team-ellipsis">{file?.name ?? "文件已失效"}</span></button>
          <button aria-label={"移除 " + (file?.name ?? "文件")} onClick={() => update({ fileIds: fileIds.filter(item => item !== id) })}><X size={13} /></button>
        </span>;
      })}
      {draft.materials.map((text, index) => <button key={index} className="team-row" onClick={() => update({ materials: draft.materials.filter((_, i) => i !== index) })}>
        <span className="team-ellipsis">{text.split("\n")[0] || "旧附件"}</span><X size={13} /></button>)}
      {uploads.map(u => <span className="team-row" key={u.id}>
        {u.error ? <button title={u.error} onClick={() => { removeUpload(u.id); upload([u.file]); }}>重新上传</button> :
          <><LoaderCircle size={13} className="is-spinning" />{Math.round(u.ratio * 100)}%</>}
        <span className="team-ellipsis">{u.file.name}</span>
        <button aria-label={"取消上传 " + u.file.name} onClick={() => removeUpload(u.id)}><X size={13} /></button>
      </span>)}
    </div>}
    <textarea ref={input} value={draft.text} placeholder="发送消息，输入 @ 提及成员" aria-label="发送群消息"
      aria-controls={mention ? listId : undefined} aria-activedescendant={mention && available.length ? listId + "-" + highlight : undefined}
      onChange={e => change(e.target.value, e.target.selectionStart)}
      onPaste={e => { if (transfer.current(e.clipboardData, true)) e.preventDefault(); }}
      onKeyDown={e => {
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === "Escape") { setMention(undefined); return; }
        if (mention && available.length && ["ArrowDown", "ArrowUp"].includes(e.key)) {
          e.preventDefault();
          const next = (highlight + (e.key === "ArrowUp" ? -1 : 1) + available.length) % available.length;
          setHighlight(next);
          document.getElementById(listId + "-" + next)?.scrollIntoView({ block: "nearest" });
        }
        if (e.key === "Enter" && !e.shiftKey) {
          e.preventDefault();
          if (mention && available[highlight]) choose(available[highlight]); else void send();
        }
      }} />
    <div className="team-row team-bar">
      <TeamAttachmentMenu onUpload={upload} onPick={onPick} />
      <button type="button" className="icon-button" title="提及成员" aria-label="提及成员" aria-expanded={!!mention}
        onClick={() => {
          if (mention) { setMention(undefined); return; }
          const start = input.current?.selectionStart ?? draft.text.length;
          setMention({ start, end: input.current?.selectionEnd ?? start, query: "" }); setHighlight(0); focus();
        }}><AtSign size={16} /></button>
      <Popover.Root><Popover.Trigger className="icon-button" title="表情" aria-label="表情"><Smile size={16} /></Popover.Trigger>
        <Popover.Portal><Popover.Content className="team-emojis" side="top" align="start" sideOffset={8}
          onCloseAutoFocus={e => { e.preventDefault(); focus(); }}>
          {["👍", "👏", "🙌", "🎉", "😊", "🤔", "❤️", "✅"].map(glyph => <Popover.Close key={glyph} onClick={() => insertText(glyph)}>{glyph}</Popover.Close>)}
        </Popover.Content></Popover.Portal></Popover.Root>
      <span className="team-grow" /><small>Enter 发送</small>
      <button type="button" className="team-send" aria-label="发送" title="发送" disabled={!canSend} onClick={() => void send()}><ArrowUp size={18} /></button>
    </div>
  </div>;
}
