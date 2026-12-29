import { useChatOwner, type CompanionLocations } from "../chat-view";
import { usePageValue, useWorkspaceVisible } from "../../../lib/workspace-resources";
import { TeamRoomWindow } from "./TeamRoomWindow";
import { CircleAlert, LoaderCircle, Plus, RefreshCw, UsersRound } from "lucide-react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useMemo, useRef, useState } from "react";
import { useLocation } from "react-router-dom";
import { toast } from "sonner";
import { notificationTeamParam, notificationGenerationParam, notificationMessageParam, notificationTaskParam } from "../../../lib/task-completion-navigation";
import { isPendingTrayRoute, settleTrayRoute } from "../../../lib/tray-navigation";
import { createPortal } from "react-dom";
import type { AiChatGroup, AiModel } from "../../../lib/ipc/bindings";
import { errorMessage } from "../../local-terminal/ipc";
import type { TeamView } from "../AiChatSidebar";
import type { TeamDraft } from "./TeamComposer";
import { Portrait, RoomEditor, TeamDirectory } from "./TeamDirectory";
import { isExecuting } from "./team-view";
import { publicText } from "./team-public-evidence";
import { useTeam, type TeamRoom, type TeamState } from "./team-api";
import "./team.css";

type Workspace = {
  positions: CompanionLocations;
  models: AiModel[];
  projects: AiChatGroup[];
  mount: HTMLDivElement | null;
  view: TeamView;
  query?: string;
  onView: (view: TeamView) => void;
  drafts: Map<string, TeamDraft>;
};

function notificationTarget(snapshot: TeamState, params: URLSearchParams) {
  const roomId = params.get(notificationTeamParam);
  const generation = params.get(notificationGenerationParam);
  const messageId = params.get(notificationMessageParam);
  const taskId = params.get(notificationTaskParam);
  const room = snapshot.rooms.find(r => r.id === roomId && String(r.generation) === generation);
  if (!room || !messageId) return;
  const message = snapshot.messages.find(m => !m.legacy && m.roomId === room.id &&
    m.generation === room.generation && m.id === messageId);
  if (!message || (taskId !== null && !message.taskIds.includes(taskId))) return;
  const matches = snapshot.turns.some(t => !t.legacy && t.roomId === room.id && t.generation === room.generation &&
    t.projectId === room.projectId && t.taskId === taskId && (!taskId || (t.planRevision > 0 && t.jobs.length > 0)) &&
    (message.author ? t.id === message.turnId : t.sourceId === message.id));
  if (matches) return { roomId: room.id, generation: room.generation, messageId, taskId, revision: snapshot.revision };
}

export function roomAttention(room: TeamRoom, revision: number, target: ReturnType<typeof notificationTarget>) {
  // The query observer can render one frame behind the notification read.
  if (target && target.roomId === room.id && target.generation === room.generation && revision >= target.revision) {
    return target;
  }
}

export default function TeamSpace({ query = "", view, onView, mount, models, projects, drafts, positions }: Workspace) {
  const visible = useWorkspaceVisible();
  const { data, act, error, pending, refresh, reconnect, connecting } = useTeam(visible);
  const [roomId, setRoomId] = usePageValue<string | null>("/ai/chat", "roomId", positions.teamPosition?.roomId ?? null);
  const matches = useMemo(() => {
    const needle = query.toLocaleLowerCase();
    if (!needle || !data) return [];
    const rooms = new Map(data.rooms.map(r => [r.id, r]));
    const groups = data.rooms.flatMap(room => room.name.toLocaleLowerCase().includes(needle)
      ? [{ room, text: "群组", id:room.id, messageId:null as string | null }] : []);
    const messages = data.messages.flatMap(message => {
      const room = rooms.get(message.roomId);
      if (!room || message.generation !== room.generation || !message.body.toLocaleLowerCase().includes(needle)) return [];
      return [{ room, text: message.body, id: message.id, messageId: message.id }];
    }).reverse();
    return [...groups, ...messages];
  }, [data, query]);
  const results = useRef<HTMLElement>(null);
  const list = useVirtualizer({
    count: matches.length, estimateSize: () => 54, getScrollElement: () => results.current,
    getItemKey: i => matches[i]!.id, enabled: Boolean(query && mount), overscan: 4,
  });
  useEffect(() => {
    if (results.current) results.current.scrollTop = 0;
  }, [query]);
  const [editor, setEditor] = useState<TeamRoom | "new" | null>(null);
  const { search, key: routeKey, pathname, state: routeState } = useLocation();
  const opening = useRef<{ key: string; request: Promise<TeamState> } | null>(null);
  const [attention, setAttention] = useState<ReturnType<typeof notificationTarget>>();
  useEffect(() => {
    if (!visible || view !== "rooms" || pathname !== "/ai/chat" || !isPendingTrayRoute(routeState, routeKey)) return;
    const params = new URLSearchParams(search);
    if (!params.has(notificationTeamParam)) return;
    if (opening.current?.key !== routeKey) opening.current = { key: routeKey, request: refresh() };
    const current = opening.current;
    let disposed = false;
    const pendingClick = () => !disposed && isPendingTrayRoute(routeState, routeKey);
    void current.request.then(snapshot => {
      if (!pendingClick()) return;
      const target = notificationTarget(snapshot, params);
      if (!target) {
        toast.info("群消息已失效或所属项目已变更");
        return;
      }
      setRoomId(target.roomId);
      setAttention(target);
    }, () => {
      if (pendingClick()) toast.error("暂时无法读取群消息，请稍后从群组中查看。");
    }).finally(() => {
      if (opening.current === current) opening.current = null;
      settleTrayRoute(routeKey);
    });
    return () => { disposed = true; };
  }, [visible, view, pathname, routeState, routeKey, search, refresh, setRoomId]);
  useChatOwner(pending || !!editor);
  const syncError = error ? <div className="team-row team-sync-issue" role="alert">
    <CircleAlert size={15} aria-hidden />
    <span className="team-ellipsis" title={publicText(errorMessage(error))}>
      {data ? "群消息同步中断，当前显示上次记录" : "暂时无法打开群组"}
    </span>
    <button className="team-row team-link" disabled={connecting} onClick={reconnect}>
      <RefreshCw size={14} aria-hidden className={connecting ? "is-spinning" : undefined} />重新连接
    </button>
  </div> : null;
  if (!data) return <div className="loading-state team-loading" role="status">{syncError ?? "正在读取群组…"}</div>;
  const controls = { data, act, pending };
  const selected = data.rooms.find(r => r.id === roomId);
  const openRoom = (id: string) => {
    if (opening.current?.key === routeKey) settleTrayRoute(routeKey);
    setAttention(undefined);
    setRoomId(id);
    onView("rooms");
  };
  const roomStats = new Map(data.rooms.map(room => [room.id, { room, unread: 0, active: false }]));
  for (const turn of data.turns) {
    const stats = roomStats.get(turn.roomId);
    if (!stats || turn.generation !== stats.room.generation || turn.projectId !== stats.room.projectId || turn.legacy) continue;
    stats.active ||= turn.taskId ? isExecuting(turn) : ["planning", "queued", "running"].includes(turn.status);
  }
  for (const message of data.messages) {
    if (message.author && message.unread) {
      const stats = roomStats.get(message.roomId);
      if (stats && message.generation === stats.room.generation) stats.unread++;
    }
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
      {query ? <nav ref={results} className="team-scroll" aria-label="群组搜索结果">
        {!matches.length && <p className="team-empty">没有匹配的群组或消息</p>}
        <div style={{ height: list.getTotalSize(), position: "relative" }}>
          {list.getVirtualItems().map(item => {
            const {room, messageId, text, id} = matches[item.index]!;
            return <button className="team-row team-room-link team-search-result" key={id}
              style={{ transform: "translateY(" + item.start + "px)", height: item.size }}
              onClick={() => {
                openRoom(room.id);
                if (messageId) setAttention({ roomId: room.id, generation: room.generation, messageId, taskId: null, revision: data.revision });
              }}>
              <UsersRound size={15} />
              <span className="team-grow"><b className="team-ellipsis">{room.name}</b><small className="team-ellipsis">{text}</small></span>
            </button>;
          })}
        </div>
      </nav> : <nav className="team-scroll" aria-label="群组列表">
        {!data.rooms.length && <p className="team-empty">还没有群组</p>}
        {[...grouped].map(([project, rooms]) => <section key={project ?? "none"}>
          <small className="team-project">{project ? projects.find(p => p.id === project)?.name ?? "项目不可用" : "无所属项目"}</small>
          {rooms.map(room => {
            const stats = roomStats.get(room.id);
            return <button className="team-row team-room-link" key={room.id} aria-pressed={selected?.id === room.id}
              onClick={() => openRoom(room.id)}>
              {room.avatar ? <Portrait member={room} size={20} /> : <UsersRound size={15} />}<span className="team-grow team-ellipsis">{room.name}</span>
              {!error && stats?.active && <LoaderCircle size={13} className="is-spinning" aria-label="协作中" />}
              {!!stats?.unread && <span className="team-unread" aria-label={`${stats.unread} 条未读消息`} title="未读消息">{stats.unread}</span>}
            </button>;
          })}
        </section>)}
      </nav>}
    </>, mount)}
    <div className="team-stage">
      {syncError}
      {view === "members" && <TeamDirectory {...controls} models={models} onClose={() => onView("rooms")} />}
      {view === "rooms" && (selected
        ? <TeamRoomWindow synced={!error} attention={roomAttention(selected, data.revision, attention)}
          onAttention={() => setAttention(undefined)} key={selected.id + "/" + selected.generation} models={models} projects={projects} positions={positions}
            drafts={drafts} room={selected} {...controls} onEdit={() => setEditor(selected)} />
        : <div className="team-select-room"><UsersRound size={32} /><p>{data.rooms.length ? "选择一个群组" : "从左侧新建群组"}</p></div>)}
    </div>
    {editor && <RoomEditor {...controls} models={models} projects={projects} onDeleted={id => {
        drafts.delete(id);
        if (id === roomId) {
          setRoomId(null);
          positions.teamPosition = null;
        }
      }}
      initial={editor === "new" ? null : editor} onClose={() => setEditor(null)} onSaved={openRoom} />}
  </>;
}
