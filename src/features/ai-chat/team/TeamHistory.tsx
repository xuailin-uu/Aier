import { useVirtualizer } from "@tanstack/react-virtual";
import { Check, ChevronDown, ChevronLeft, ChevronRight, CircleAlert, CircleCheck, CircleDashed, CircleQuestionMark, Clock3, X } from "lucide-react";
import { Popover } from "radix-ui";
import { useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type Ref } from "react";
import { toast } from "sonner";

import { SearchField } from "../../../components/ui/SearchField";
import { memberLabel, Portrait, type TeamControls } from "./TeamDirectory";
import { memberOption } from "./team-mentions";
import { teamFileBelongsTo } from "./team-files";
import { TeamFileCard } from "./TeamFiles";
import { MessagePart, type MessageActions } from "./TeamMessageActions";
import type { Outgoing } from "./TeamComposer";
import type { TeamMessage, TeamTurn } from "./team-api";
import { messageDay, messageTime, readSummary, replyIssues, replyProgress, taskAnchors, timeAnchors, type TeamDraft } from "./team-view";
import "./team-history.css";

export type TeamHistoryHandle = { bottom: () => void };
type Props = TeamControls & MessageActions & {
  ref: Ref<TeamHistoryHandle>;
  messages: TeamMessage[];
  tasks: TeamTurn[];
  turns: TeamTurn[];
  draft: TeamDraft;
  search: boolean;
  visible: boolean;
  synced: boolean;
  onSearch: (show: boolean) => void;
  jump?: { id: string } | undefined;
  onTask: (key: string) => void;
  outbox?: Outgoing | undefined;
};

export function ReadReceipt({ message, turn, showNames, issue }: {
  message: TeamMessage; turn?: TeamTurn | undefined; showNames: boolean; issue?: string | undefined;
}) {
  const { count, total, complete } = readSummary(message);
  const unknown = message.legacy && count === 0;
  const receiptLabel = unknown ? "历史阅读状态未知" : !total ? "暂无阅读记录" : undefined;
  const [hover, setHover] = useState(false);
  const [pinned, setPinned] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const enter = () => { clearTimeout(timer.current); setHover(true); };
  const leave = () => { timer.current = setTimeout(() => setHover(false), 150); };
  return <div className="team-read">
    <Popover.Root open={hover || pinned} onOpenChange={value => { setPinned(value); if (!value) setHover(false); }}>
      <Popover.Trigger aria-label={(receiptLabel ?? "阅读情况 " + count + "/" + total) + (issue ? "，回复异常" : "")}
        title={issue ? "查看回复异常和阅读情况" : unknown ? receiptLabel : count ? "已读 " + count + "/" + total : "已送达，暂无阅读记录"}
        onPointerEnter={enter} onPointerLeave={leave} onClick={e => { e.preventDefault(); setPinned(!pinned); setHover(false); }}>
        {issue && <CircleAlert size={15} aria-hidden className="team-send-failed" />}
        {unknown ? <CircleQuestionMark size={15} aria-hidden /> :
          complete ? <CircleCheck size={16} className="team-read-all" /> : count ? <span>{count}</span> : !issue && <Check size={15} className="team-delivered" aria-hidden />}
      </Popover.Trigger>
      <Popover.Portal><Popover.Content className="team-read-details" side="top" align="end" sideOffset={6}
        onOpenAutoFocus={e => e.preventDefault()} onPointerEnter={enter} onPointerLeave={leave}
        onEscapeKeyDown={() => { setPinned(false); setHover(false); }}>
        {issue && <div className="team-reply-issue"><strong>回复未完成</strong><div>{issue}</div></div>}
        <strong>{receiptLabel ?? "已读 " + count + " / " + total}</strong>
        {message.targetIds.map(id => {
          const member = turn?.roster.find(m => m.id === id);
          const read = message.receipts.find(r => r.memberId === id);
          return <div key={id} className="team-row" role="group" aria-label={member && memberOption(member, turn?.roster ?? [], showNames)}>
            {member && <Portrait member={member} size={24} showName={showNames} />}
            <span className="team-grow">{member ? memberLabel(member) : "原成员"}</span>
            {member && showNames && <small>{member.name}</small>}
            {read ? <time dateTime={read.at} title={new Date(read.at).toLocaleString("zh-CN")}>{messageTime(read.at)} 已读</time> : <small>{message.legacy ? "无阅读记录" : "未读"}</small>}
          </div>;
        })}
      </Popover.Content></Popover.Portal>
    </Popover.Root>
  </div>;
}

function TaskLink({ task, onTask }: { task: TeamTurn; onTask: (key: string) => void }) {
  const count = task.jobs.filter(job => job.status === "done").length;
  const Status = task.status === "done" ? CircleCheck : ["failed", "interrupted", "partial"].includes(task.status) ? CircleAlert : CircleDashed;
  return <button className="team-task-link team-row" data-status={task.status} onClick={() => task.taskId && onTask(task.taskId)}>
    <Status size={15} /><span className="team-ellipsis">{task.title || task.text || task.jobs[0]?.goal}</span>
    <small>{count}/{task.jobs.length}</small><ChevronRight size={13} />
  </button>;
}

export function TeamHistory({ ref, room, data, messages, turns, draft, tasks, search, visible, synced, onSearch, onTask, jump, act, outbox, ...actions }: Props) {
  const scroll = useRef<HTMLDivElement>(null);
  const [above, setAbove] = useState(draft.bottom === false);
  const following = useRef(draft.bottom !== false);
  const [query, setQuery] = useState("");
  const [hit, setHit] = useState(0);
  const [selected, setSelected] = useState<string>();
  const [expandedMessages, setExpandedMessages] = useState(() => new Set<string>());
  const [initialUnread] = useState(messages.find(m => m.unread)?.id);
  const unread = messages.filter(m => m.unread);
  const pending = outbox && !messages.some(m => m.id === outbox.id) ? outbox : undefined;
  const { days, stamps } = useMemo(() => timeAnchors(messages), [messages]);
  const byId = useMemo(() => new Map(messages.map(m => [m.id, m])), [messages]);
  const turnsById = useMemo(() => new Map(turns.map(t => [t.id, t])), [turns]);
  const progress = useMemo(() => synced && visible ? replyProgress(turns, room.showNames, messages, tasks) : undefined,
    [synced, visible, turns, room.showNames, messages, tasks]);
  const issues = useMemo(() => replyIssues(turns), [turns]);
  const priorIssues = useRef(issues);
  useEffect(() => {
    if (visible && document.visibilityState === "visible") {
      for (const [id, reason] of issues) {
        if (!priorIssues.current.has(id)) {
          toast.error("群组回复未完成", { id: "team-reply-" + id, description: reason });
        }
      }
    }
    priorIssues.current = issues;
  }, [visible, issues]);
  const anchors = useMemo(() => taskAnchors(messages), [messages]);
  const linked = useMemo(() => new Map(tasks.map(t => [t.taskId, t])), [tasks]);
  const files = useMemo(() => new Map(data.files.filter(f => teamFileBelongsTo(room, f)).map(f => [f.id, f])),
    [data.files, room]);
  const found = useMemo(() => {
    const q = query.trim().toLocaleLowerCase();
    return search && q ? messages.filter(m => [m.body, m.author?.position, room.showNames && m.author?.name,
      ...m.fileIds.map(id => files.get(id)?.name)].some(v => v && v.toLocaleLowerCase().includes(q))) : [];
  }, [query, search, messages, room.showNames, files]);
  const [resume] = useState(() => {
    if (draft.bottom !== false || !draft.anchorId || draft.top === 0) return;
    const index = messages.findIndex(m => m.id === draft.anchorId);
    if (index >= 0) return { id: draft.anchorId, index, inset: draft.anchorOffset ?? 0 };
  });
  const [restoring, setRestoring] = useState(!!resume);
  const estimatedHeight = 94;
  const paddingStart = 22;
  const list = useVirtualizer({
    count: messages.length + (pending ? 1 : 0),
    getScrollElement: () => scroll.current,
    getItemKey: index => messages[index]?.id ?? pending?.id ?? index,
    estimateSize: () => estimatedHeight,
    paddingStart,
    useAnimationFrameWithResizeObserver: true,
    paddingEnd: 5,
    initialOffset: resume ? paddingStart + resume.index * estimatedHeight : draft.top ?? 0,
    overscan: 5,
  });
  useLayoutEffect(() => {
    list.shouldAdjustScrollPositionOnItemSizeChange = (row, _, instance) =>
      row.end <= (instance.scrollOffset ?? 0);
    return () => { list.shouldAdjustScrollPositionOnItemSizeChange = undefined; };
  }, [list]);
  const rows = list.getVirtualItems();
  const height = list.getTotalSize();
  const toBottom = useCallback(() => {
    setRestoring(false);
    following.current = true;
    draft.bottom = true;
    const el = scroll.current;
    if (el) el.scrollTop = el.scrollHeight;
    setAbove(false);
  }, [draft]);
  useImperativeHandle(ref, () => ({ bottom: toBottom }), [toBottom]);
  useLayoutEffect(() => {
    const node = scroll.current;
    if (!node || !visible) return;
    const observer = new ResizeObserver(() => {
      if (following.current && node.clientHeight) toBottom();
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, [visible, toBottom]);
  const reveal = useCallback((id: string) => {
    const index = messages.findIndex(m => m.id === id);
    if (index < 0) { toast.warning("找不到原消息"); return; }
    setRestoring(false);
    following.current = false;
    list.scrollToIndex(index, { align: "center" });
    setSelected(id);
  }, [list, messages]);
  const previousJump = useRef<typeof jump>(undefined);
  useLayoutEffect(() => {
    if (!visible || !scroll.current?.clientHeight) return;
    if (jump && previousJump.current !== jump) {
      previousJump.current = jump;
      setQuery("");
      reveal(jump.id);
      return;
    }
    if (following.current) {
      toBottom();
      return;
    }
    if (!restoring || !resume) return;
    const root = scroll.current;
    const index = messages.findIndex(m => m.id === resume.id);
    if (index < 0) {
      setRestoring(false);
      return;
    }
    const target = rows.find(row => row.index === index);
    if (!target) {
      if (rows.length) {
        const offset = list.getOffsetForIndex(index, "start");
        if (offset) root.scrollTop = offset[0];
      }
      return;
    }
    const align = () => {
      const cell = root.querySelector<HTMLElement>(`[data-index="${index}"]`);
      if (!cell || !cell.offsetHeight) return;
      const inset = Math.min(resume.inset, cell.offsetHeight - 1);
      const delta = cell.getBoundingClientRect().top - root.getBoundingClientRect().top + inset;
      if (Math.abs(delta) > 0.5 / devicePixelRatio) root.scrollTop += delta;
    };
    align();
    let frame = requestAnimationFrame(() => {
      align();
      frame = requestAnimationFrame(() => {
        align();
        setRestoring(false);
      });
    });
    return () => cancelAnimationFrame(frame);
  }, [visible, height, jump, reveal, restoring, resume, rows, list, messages, toBottom]);
  useEffect(() => {
    if (!selected) return;
    const timer = setTimeout(() => setSelected(undefined), 1700);
    return () => clearTimeout(timer);
  }, [selected]);
  const target = found[hit]?.id;
  useEffect(() => { if (target) reveal(target); }, [target, reveal]);
  const sendingReads = useRef(new Set<string>());
  const apply = useRef(act);
  apply.current = act;
  const rowKeys = rows.map(item => item.key).join(",");
  useEffect(() => {
    const root = scroll.current;
    if (!root || !visible || restoring || !messages.some(m => m.unread)) return;
    const requests = sendingReads.current;
    let frame = 0;
    const check = () => {
      if (document.visibilityState !== "visible" || !document.hasFocus() || !root.isConnected || root.clientHeight <= 0) return;
      const bounds = root.getBoundingClientRect();
      const ids = Array.from(root.querySelectorAll<HTMLElement>("[data-unread=true]")).flatMap(item => {
        const box = item.getBoundingClientRect();
        const id = item.dataset.teamMessage;
        if (!id || requests.has(id) || box.bottom <= bounds.top || box.top >= bounds.bottom || !box.width || !box.height) return [];
        const x = (Math.max(box.left, bounds.left) + Math.min(box.right, bounds.right)) / 2;
        const y = (Math.max(box.top, bounds.top) + Math.min(box.bottom, bounds.bottom)) / 2;
        const top = document.elementFromPoint(x, y);
        return top && item.contains(top) ? [id] : [];
      });
      if (!ids.length) return;
      ids.forEach(id => requests.add(id));
      void apply.current({ kind: "read", roomId: room.id, generation: room.generation, messageIds: ids })
        .catch(() => {}).finally(() => ids.forEach(id => requests.delete(id)));
    };
    const schedule = () => { cancelAnimationFrame(frame); frame = requestAnimationFrame(check); };
    const observer = new IntersectionObserver(schedule, { root });
    root.querySelectorAll("[data-unread=true]").forEach(node => observer.observe(node));
    window.addEventListener("focus", schedule);
    document.addEventListener("visibilitychange", schedule);
    root.addEventListener("scroll", schedule, { passive: true });
    schedule();
    return () => {
      observer.disconnect();
      window.removeEventListener("focus", schedule);
      document.removeEventListener("visibilitychange", schedule);
      root.removeEventListener("scroll", schedule);
      cancelAnimationFrame(frame);
    };
  }, [rowKeys, room.id, room.generation, messages, visible, restoring]);
  return <>
    {search && <div className="team-row team-chat-search">
      <SearchField value={query} autoFocus aria-label="搜索群消息" placeholder="搜索群消息" onValueChange={value => { setHit(0); setQuery(value); }}
        onKeyDown={event => {
          if (event.key === "Escape") { onSearch(false); setQuery(""); }
          if (event.key === "Enter" && found.length) setHit((hit + 1) % found.length);
        }} />
      <small>{query ? found.length ? `${hit + 1}/${found.length} 条` : "没有匹配消息" : ""}</small>
      <button className="icon-button" aria-label="上一条" disabled={!found.length} onClick={() => setHit((hit + found.length - 1) % found.length)}><ChevronLeft size={15} /></button>
      <button className="icon-button" aria-label="下一条" disabled={!found.length} onClick={() => setHit((hit + 1) % found.length)}><ChevronRight size={15} /></button>
      <button className="icon-button" aria-label="关闭查找" onClick={() => { onSearch(false); setQuery(""); }}><X size={15} /></button>
    </div>}
    <div className="team-history-wrap">
      <div role="log" aria-label="群消息" data-team-history className="team-scroll team-history" ref={scroll}
        onPointerDownCapture={() => setRestoring(false)}
        onWheelCapture={() => setRestoring(false)}
        onKeyDownCapture={() => setRestoring(false)}
        onScroll={event => {
          const box = event.currentTarget;
          if (!box.clientHeight || !visible || restoring) return;
          following.current = box.scrollHeight - box.scrollTop - box.clientHeight <= 50;
          setAbove(!following.current);
          draft.bottom = following.current;
          draft.top = Math.max(0, box.scrollTop);
          const first = list.getVirtualItemForOffset(draft.top);
          if (first) {
            draft.anchorId = messages[first.index]?.id ?? null;
            draft.anchorOffset = Math.max(0, draft.top - first.start);
          }
        }}>
        <div className="team-history-list" style={{ height }}>
          {!messages.length && !pending && <p className="team-empty">还没有消息</p>}
          {rows.map(row => {
            const message = messages[row.index];
            const author = message?.author;
            const activity = message ? progress?.get(message.id) : undefined;
            const quoted = message?.quoteId ? byId.get(message.quoteId) : undefined;
            return <div data-index={row.index} ref={list.measureElement} key={row.key} className="team-history-position"
              style={{ transform: `translateY(${row.start}px)` }}>
              {message && days.has(message.id) && <div className="team-message-date">{messageDay(message.createdAt)}</div>}
              {message && initialUnread === message.id && <div className="team-message-date">以下是新消息</div>}
              {message ? <article className="team-message" data-team-message={message.id} data-self={!author}
                data-highlight={selected === message.id} data-unread={message.unread}>
                {author && <Portrait member={author} size={36} showName={room.showNames} />}
                <div className="team-message-content">
                  {author && <div className="team-row team-message-meta"><b>{memberLabel(author)}</b>
                    {room.showNames && <small>{author.name}</small>}</div>}
                  <div className="team-message-body">
                    {message.quoteId && <button className="team-quote" disabled={!quoted} onClick={() => quoted && reveal(quoted.id)}>
                      {quoted ? (quoted.author ? memberLabel(quoted.author) : "我") + "　" +
                        (message.quoteFileId ? files.get(message.quoteFileId)?.name ?? "原文件已失效" : quoted.body || "附件") : "原消息已不可用"}
                    </button>}
                    {message.body && <MessagePart {...actions} room={room} message={message} longText={{
                      open: expandedMessages.has(message.id),
                      toggle: value => {
                        following.current = false;
                        draft.bottom = false;
                        setExpandedMessages(prev => {
                          const next = new Set(prev);
                          if (value) next.add(message.id);
                          else next.delete(message.id);
                          return next;
                        });
                      },
                    }}>{message.body}</MessagePart>}
                    {message.fileIds.map(id => {
                      const file = files.get(id);
                      return file ? <MessagePart {...actions} key={id} room={room} message={message} file={file}>
                        <TeamFileCard room={room} file={file} onPreview={() => actions.onPreview(file)} onInsert={() => actions.onInsert(file)} />
                      </MessagePart> : <small key={id}>原文件已失效</small>;
                    })}
                    {!author && <ReadReceipt message={message} turn={turnsById.get(message.turnId)}
                      issue={issues.get(message.id)} showNames={room.showNames} />}
                  </div>
                  {message.taskIds.map(key => {
                    if (anchors.get(message.turnId + ":" + key) !== message.id || activity?.some(row => row.task?.taskId === key)) return null;
                    const task = linked.get(key);
                    return task && <TaskLink key={key} task={task} onTask={onTask} />;
                  })}
                  {stamps.has(message.id) && <time dateTime={message.createdAt} className="team-stamp">{messageTime(message.createdAt)}</time>}
                </div>
              </article> : pending && <article className="team-message" data-self>
                <div className="team-message-content"><div className="team-message-body">
                  {pending.text && <div className="team-bubble">{pending.text}</div>}
                  {pending.files.map(file => <small key={file.id}>{file.name}</small>)}
                  <span className="team-read">{pending.failed
                    ? <CircleAlert size={16} className="team-send-failed" aria-label="发送失败，已保留草稿" />
                    : <Clock3 size={15} aria-label="发送中" />}</span>
                </div></div>
              </article>}
              {activity?.map(({ id, member, position, text, detail, task }) =>
                <article key={id} className="team-message team-reply-progress" data-self={false}>
                  {member && <Portrait member={member} size={36} showName={room.showNames} />}
                  <div className="team-message-content">
                    <div role="status" aria-atomic="true">
                      {member && <div className="team-row team-message-meta"><b>{position}</b>
                        {room.showNames && <small>{member.name}</small>}</div>}
                      <div className="team-bubble">{text}{detail && <div>{detail}</div>}</div>
                    </div>
                    {task && <TaskLink task={task} onTask={onTask} />}
                  </div>
                </article>)}
            </div>;
          })}
        </div>
      </div>
      {above && <button className="team-row team-history-down" onClick={toBottom}>
        <ChevronDown size={14} />{unread.length ? unread.length + " 条新消息" : "回到底部"}</button>}
    </div>
  </>;
}
