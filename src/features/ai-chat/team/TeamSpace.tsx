import { useChatOwner, type CompanionLocations } from "../chat-view";
import { usePageValue, useWorkspaceVisible } from "../../../lib/workspace-resources";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import { ClipboardList, LoaderCircle, Plus, Settings, UsersRound, X } from "lucide-react";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { AiChatGroup, AiChatMessage, AiModel, AiTeamViewPosition } from "../../../lib/ipc/bindings";
import { errorMessage } from "../../local-terminal/ipc";
import type { TeamView } from "../AiChatSidebar";
import { TeamComposer, type TeamDraft } from "./TeamComposer";
import { Portrait, RoomEditor, TeamDirectory, type TeamControls } from "./TeamDirectory";
import { isActive, TeamReceipt, TeamTasks } from "./TeamTasks";
import { useTeam, type TeamRoom, type TeamTurn } from "./team-api";
import "./team.css";

type Workspace = {
  positions: CompanionLocations;
  models: AiModel[];
  projects: AiChatGroup[];
  mount: HTMLDivElement | null;
  view: TeamView;
  onView: (view: TeamView) => void;
  messages: AiChatMessage[];
  drafts: Map<string, TeamDraft>;
};

function RoomHistory({ turns, act, pending, onOpen, onReply, position }: Pick<TeamControls, "act" | "pending"> & {
  position: AiTeamViewPosition; onReply: (turn: TeamTurn) => void; turns: TeamTurn[]; onOpen: (turnId: string, jobId?: string) => void;
}) {
  const scroll = useRef<HTMLDivElement>(null);
  const follow = useRef(position.bottom);
  const restore = useRef(!position.bottom);
  // A question may contain an unsent answer. Keep that row and its owner
  // mounted when a hidden viewport first reports a height of zero.
  const pinned = useMemo(() => turns.flatMap((turn, index) =>
    turn.jobs.some(job => job.question) ? [index] : []), [turns]);
  const list = useVirtualizer({
    rangeExtractor: range => pinned.length
      ? [...new Set([...defaultRangeExtractor(range), ...pinned])].sort((a, b) => a - b)
      : defaultRangeExtractor(range),
    count: turns.length, getScrollElement: () => scroll.current, estimateSize: () => 220,
    getItemKey: index => turns[index]!.id, overscan: 3, initialOffset: position.top ?? 0,
  });
  const height = list.getTotalSize();
  // TanStack skips rangeExtractor for an empty viewport. Retaining the same
  // keyed rows in this case keeps partial answers outside disposable layout.
  const items = list.getVirtualItems();
  const rows = items.length ? items : pinned.map(index => ({ index, key: turns[index]!.id, start: 0 }));
  useLayoutEffect(() => {
    if (!scroll.current) return;
    if (follow.current) scroll.current.scrollTop = height;
    else if (restore.current && height > 0) {
      scroll.current.scrollTop = position.top ?? 0;
      restore.current = false;
    }
  }, [height, position]);
  return <div role="log" className="team-scroll" ref={scroll} onScroll={event => {
    const node = event.currentTarget;
    if (!node.clientHeight || restore.current) return;
    position.top = Math.max(0, node.scrollTop);
    position.bottom = follow.current = node.scrollHeight - node.scrollTop - node.clientHeight <= 4;
  }}>
    {!turns.length && <p className="team-empty">发送消息让主控分工，也可指定成员或邀请全员讨论。</p>}
    <div className="team-history" style={{ height }}>
      {rows.map(item => <div key={item.key} data-index={item.index} ref={list.measureElement}
        style={{ transform: `translateY(${item.start}px)` }}>
        <TeamReceipt onReply={onReply} turn={turns[item.index]!} act={act} pending={pending} onOpen={onOpen} />
      </div>)}
    </div>
  </div>;
}

function RoomWindow({ room, projects, data, act, pending, messages, drafts, positions, onEdit, onClose }: TeamControls &
  Pick<Workspace, "messages" | "drafts" | "projects" | "positions"> & { room: TeamRoom; onEdit: () => void; onClose: () => void }) {
  const [position] = useState<AiTeamViewPosition>(() => positions.teamPosition?.roomId === room.id
    ? positions.teamPosition : { roomId: room.id, revision: data.revision, top: 0, bottom: true,
      replyId: null, turnId: null, jobId: null });
  const [replyId, setReplyId] = useState(position.replyId);
  const visible = useWorkspaceVisible();
  const [panel, setPanel] = useState<{ turnId: string; jobId: string | undefined } | null>(() =>
    position.turnId ? { turnId: position.turnId, jobId: position.jobId ?? undefined } : null);
  useLayoutEffect(() => {
    position.turnId = panel?.turnId ?? null;
    position.jobId = panel?.jobId ?? null;
    position.replyId = replyId;
    position.revision = Math.max(position.revision, data.revision);
    positions.teamPosition = position;
  }, [panel, replyId, data.revision, position, positions]);
  const setReply = (turn?: TeamTurn) => setReplyId(turn?.id ?? null);
  const open = (turnId: string, jobId?: string) => setPanel({ turnId, jobId });
  const members = data.members.filter(m => room.memberIds.includes(m.id));
  const turns = useMemo(() => data.turns.filter(t => t.roomId === room.id), [data.turns, room.id]);
  const reply = turns.find(turn => turn.id === replyId);
  // An unanswered typed response remains with its original form. The room
  // feed stops when hidden and refreshes from the authoritative revision.
  const keepQuestion = turns.some(turn => turn.jobs.some(job => job.question));
  const last = turns.at(-1);
  const current = turns.find(t => t.id === panel?.turnId);
  return <div className="team-windows">
    <section className="team-float team-room" aria-label={room.name}>
      <header className="team-row">
        <strong className="team-grow team-ellipsis">{room.name}</strong>
        <span className="team-portraits">{members.map(m => <Portrait key={m.id} member={m} />)}</span>
        <button className="icon-button" aria-label="任务记录" title="任务记录" disabled={!last}
          onClick={() => { if (current) setPanel(null); else if (last) open(last.id); }}><ClipboardList size={16} /></button>
        <button className="icon-button" aria-label="群组设置" title="群组设置" onClick={onEdit}><Settings size={16} /></button>
        <button className="icon-button" aria-label="关闭群聊" onClick={onClose}><X size={16} /></button>
      </header>
      <div className="team-row team-leader">
        <span className="team-grow">主控 · {members.find(m => m.id === room.leaderId)?.name}</span>
        {projects.some(project => project.id === room.projectId && project.remoteProjectDirectory) &&
          <span>全员讨论仅参考群内资料，不读取远程目录</span>}
        {members.length} 位成员
      </div>
      {(visible || keepQuestion) && <RoomHistory position={position} onReply={setReply} turns={turns} act={act} pending={pending} onOpen={open} />}
      <TeamComposer key={reply?.id ?? room.id} reply={reply} onReplyDone={() => setReply(undefined)} roomId={room.id} drafts={drafts} members={members} messages={messages} act={act} pending={pending} />
    </section>
    {visible && current && <TeamTasks turn={current} turns={turns} jobId={panel?.jobId} onOpen={open} onClose={() => setPanel(null)} />}
  </div>;
}

export default function TeamSpace({ view, onView, mount, models, projects, messages, drafts, positions }: Workspace) {
  const visible = useWorkspaceVisible();
  const { data, act, error, pending } = useTeam(visible);
  const [roomId, setRoomId] = usePageValue<string | null>("/ai/chat", "roomId", positions.teamPosition?.roomId ?? null);
  const [editor, setEditor] = useState<TeamRoom | "new" | null>(null);
  useChatOwner(pending || !!editor);
  if (!data) return <div className="loading-state team-loading" role="status">{error ? errorMessage(error) : "正在读取群组…"}</div>;
  const controls = { data, act, pending };
  const selected = data.rooms.find(r => r.id === roomId);
  const openRoom = (id: string) => {
    if (positions.teamPosition?.roomId !== id) positions.teamPosition = null;
    setRoomId(id);
    onView("rooms");
  };
  const roomStats = new Map<string, { unread: number; active: boolean }>();
  for (const turn of data.turns) {
    const stats = roomStats.get(turn.roomId) ?? { unread: 0, active: false };
    stats.active ||= isActive(turn.status);
    if (turn.unread || turn.jobs.some(job => job.status === "waiting" || job.question)) stats.unread++;
    roomStats.set(turn.roomId, stats);
  }
  const grouped = new Map<string | null, TeamRoom[]>();
  for (const room of data.rooms) {
    const rooms = grouped.get(room.projectId) ?? [];
    rooms.push(room);
    grouped.set(room.projectId, rooms);
  }
  return <>
    {mount && createPortal(<>
      <div className="team-row team-nav-head">
        <strong className="team-grow">我的群组</strong>
        <button className="icon-button" onClick={() => setEditor("new")} aria-label="新建群组" title="新建群组"><Plus size={16} /></button>
      </div>
      <nav className="team-scroll" aria-label="群组列表">
        {!data.rooms.length && <p className="team-empty">还没有群组</p>}
        {[...grouped].map(([project, rooms]) => <section key={project ?? "none"}>
          <small className="team-project">{project ? projects.find(p => p.id === project)?.name ?? "项目不可用" : "无所属项目"}</small>
          {rooms.map(room => {
            const stats = roomStats.get(room.id);
            return <button className="team-row team-room-link" key={room.id} aria-pressed={selected?.id === room.id}
              onClick={() => openRoom(room.id)}>
              <UsersRound size={15} /><span className="team-grow team-ellipsis">{room.name}</span>
              {stats?.active && <LoaderCircle size={13} className="is-spinning" aria-label="协作中" />}
              {!!stats?.unread && <span className="team-unread" title="未读或待处理">{stats.unread}</span>}
            </button>;
          })}
        </section>)}
      </nav>
    </>, mount)}
    <div className="team-stage">
      {view === "members" && <TeamDirectory {...controls} models={models} onClose={() => onView("rooms")} />}
      {view === "rooms" && selected && <RoomWindow positions={positions} projects={projects} key={selected.id} room={selected} {...controls} drafts={drafts}
        messages={messages} onClose={() => { positions.teamPosition = null; setRoomId(null); }} onEdit={() => setEditor(selected)} />}
    </div>
    {editor && <RoomEditor {...controls} models={models} projects={projects} onDeleted={id => drafts.delete(id)}
      initial={editor === "new" ? null : editor} onClose={() => setEditor(null)} onSaved={openRoom} />}
  </>;
}
