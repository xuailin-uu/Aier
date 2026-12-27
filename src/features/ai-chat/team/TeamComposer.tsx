import { useChatFileSelection, useChatOwner } from "../chat-view";
import { AtSign, MessageSquareShare, Paperclip, SendHorizontal, X } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import {
  DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
} from "../../../components/ui";
import type { AiChatMessage } from "../../../lib/ipc/bindings";
import type { TeamMember, TeamTurn } from "./team-api";
import type { TeamControls } from "./TeamDirectory";

export type TeamDraft = { id: string; text: string; mentions: string[]; materials: string[] };

function emptyDraft(): TeamDraft {
  return { id: crypto.randomUUID(), text: "", mentions: [], materials: [] };
}

async function readMaterial(file: File) {
  const text = new TextDecoder("utf-8", { fatal: true }).decode(await file.arrayBuffer());
  if (text.includes("\0")) throw new Error("文件包含二进制内容");
  return file.name + "\n" + text;
}

export function TeamComposer({ roomId, members, messages, drafts, act, pending, reply, onReplyDone }: Pick<TeamControls, "act" | "pending"> & {
  reply?: TeamTurn | undefined; onReplyDone?: () => void;
  roomId: string; members: TeamMember[]; messages: AiChatMessage[]; drafts: Map<string, TeamDraft>;
}) {
  const draftKey = reply ? roomId + "/" + reply.id : roomId;
  const [draft, setDraft] = useState(() => drafts.get(draftKey) ?? emptyDraft());
  const [mentionOpen, setMentionOpen] = useState(false);
  const [reading, setReading] = useState(false);
  useChatOwner(reading || pending);
  const uploads = useRef<HTMLInputElement>(null);
  const selectFiles = useChatFileSelection();
  const input = useRef<HTMLTextAreaElement>(null);
  const sending = useRef(false);
  const change = (next: Partial<TeamDraft>) => {
    const value = { ...(drafts.get(draftKey) ?? draft), ...next, id: crypto.randomUUID() };
    drafts.set(draftKey, value);
    setDraft(value);
  };
  const toggle = (id: string) => change({
    mentions: draft.mentions.includes(id) ? draft.mentions.filter(mid => mid !== id) : [...draft.mentions, id],
  });
  const send = async () => {
    if (!draft.text.trim() || sending.current || pending || reading) return;
    const targets = draft.mentions.map(id => members.find(m => m.id === id)?.name);
    if (targets.includes(undefined)) return void toast.warning("指定成员已离开群组，请重新选择");
    const text = reply
      ? [reply.text, "待澄清的问题：" + reply.summary, "用户补充：" + draft.text].join("\n")
      : [...targets.map(name => "@" + name), draft.text].join(" ");
    sending.current = true;
    try {
      await act({ kind: "send", ...draft, text, roomId,
        mentions: reply?.mentions ?? draft.mentions,
        materials: reply ? [...reply.materials, ...draft.materials] : draft.materials,
      });
      if (drafts.get(draftKey)?.id === draft.id) {
        drafts.delete(draftKey);
        setDraft(emptyDraft());
        if (reply) onReplyDone?.();
      }
    } catch {
      // The mutation reports its own error. Keep this ID for a safe retry.
    } finally { sending.current = false; }
  };
  const shareable = messages.filter(m => m.content.trim() && m.status !== "streaming");
  return <form className="team-composer" onSubmit={event => { event.preventDefault(); void send(); }}>
    <div className="team-row team-chips">
      {reply && <button type="button" className="team-link" title={reply.text} onClick={onReplyDone}>
        <span className="team-ellipsis">补充原消息 · {reply.text}</span><X size={12} />
      </button>}
      {draft.mentions.map(id => <button type="button" key={id} className="team-link" onClick={() => toggle(id)}>
        @{members.find(m => m.id === id)?.name ?? "已移除"} <X size={12} />
      </button>)}
      {draft.materials.map((material, i) => <button key={i} type="button" className="team-link"
        title={material.split("\n", 1)[0]} onClick={() => change({ materials: draft.materials.filter((_, index) => index !== i) })}>
        <Paperclip size={12} /><span className="team-ellipsis">{material.split("\n", 1)[0]}</span><X size={12} />
      </button>)}
    </div>
    <textarea ref={input} rows={2} placeholder={reply ? "按原参与范围补充说明" : "发送消息，输入 @ 指定成员"} aria-label="群组消息"
      value={draft.text} onChange={event => change({ text: event.target.value })}
      onKeyDown={event => {
        if (event.nativeEvent.isComposing) return;
        if (!reply && event.key === "@" && !event.currentTarget.value.slice(0, event.currentTarget.selectionStart).trimEnd()) {
          event.preventDefault(); setMentionOpen(true);
        }
        if (event.key === "Enter" && !event.shiftKey) { event.preventDefault(); void send(); }
      }} />
    <div className="team-row">
      <input hidden ref={uploads} type="file" multiple accept="text/*,.md,.json,.csv,.toml,.yaml,.rs,.tsx,.ts,.js"
        onChange={async event => {
          const files = Array.from(event.target.files ?? []);
          event.target.value = "";
          if (!files.length) return;
          setReading(true);
          try {
            const contents = await Promise.all(files.map(readMaterial));
            change({ materials: [...(drafts.get(draftKey) ?? draft).materials, ...contents] });
          } catch { toast.error("读取附件失败，请选择 UTF-8 文本文件"); }
          finally { setReading(false); }
        }} />
      <button className="icon-button" type="button" title="添加文本资料" aria-label="添加文本资料"
        disabled={reading} onClick={() => selectFiles(uploads.current)}><Paperclip size={16} /></button>
      {!reply && <DropdownMenu open={mentionOpen} onOpenChange={setMentionOpen}>
        <DropdownMenuTrigger asChild><button type="button" className="icon-button" title="指定成员" aria-label="指定成员"><AtSign size={16} /></button></DropdownMenuTrigger>
        <DropdownMenuContent align="start" onCloseAutoFocus={e => { e.preventDefault(); input.current?.focus(); }}>
          {members.map(m => <DropdownMenuCheckboxItem key={m.id} checked={draft.mentions.includes(m.id)}
            onSelect={e => e.preventDefault()} onCheckedChange={() => toggle(m.id)}>{m.name} · {m.role}</DropdownMenuCheckboxItem>)}
        </DropdownMenuContent>
      </DropdownMenu>}
      {!!shareable.length && <DropdownMenu>
        <DropdownMenuTrigger asChild><button className="icon-button" type="button" title="添加当前会话中的消息" aria-label="添加当前会话中的消息">
          <MessageSquareShare size={16} />
        </button></DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="team-message-picker">
          {shareable.map(m => <DropdownMenuItem key={m.id} onSelect={() => change({
            materials: [...draft.materials, `来自会话 · ${m.role === "user" ? "我的消息" : "回复"} #${m.sequence}\n${m.content}`],
          })}><span className="team-ellipsis">{m.role === "user" ? "我" : "助手"} · {m.content}</span></DropdownMenuItem>)}
        </DropdownMenuContent>
      </DropdownMenu>}
      <small className="team-grow">{reading ? "读取中…" : null}</small>
      <button type="submit" className="button button--primary" aria-label="发送群组消息" disabled={pending || reading || !draft.text.trim()}>
        <SendHorizontal size={16} />
      </button>
    </div>
  </form>;
}
