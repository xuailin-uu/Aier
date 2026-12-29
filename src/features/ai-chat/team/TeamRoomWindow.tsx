import { ChevronLeft, ChevronRight, ClipboardList, Maximize2, Minimize2, Search, UsersRound, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { toast } from "sonner";

import { useStatusBarTargets } from "../../../components/shell/use-status-bar-targets";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../../../components/ui";
import * as Tabs from "../../../components/ui/ResponsiveTabs";
import type { AiChatGroup, AiModel } from "../../../lib/ipc/bindings";
import { useWorkspaceVisible } from "../../../lib/workspace-resources";
import type { CompanionLocations } from "../chat-view";
import { TeamComposer, type TeamComposerHandle, type Outgoing } from "./TeamComposer";
import { MemberEditor, Portrait, type TeamControls } from "./TeamDirectory";
import { teamFileBelongsTo } from "./team-files";
import { TeamFilePicker, TeamFilePreview } from "./TeamFiles";
import { TeamHistory, type TeamHistoryHandle } from "./TeamHistory";
import { TeamNotes } from "./TeamNotes";
import { TeamRoomInfo } from "./TeamRoomInfo";
import { taskList, TeamTasks } from "./TeamTasks";
import { TeamUsage } from "./TeamUsage";
import type { TeamFile, TeamMember, TeamMessage, TeamRoom } from "./team-api";
import { isExecuting, panels, panelOf, roomDraft, taskVersions, type RoomPanel, type TeamDraft } from "./team-view";
import "./team-room.css";

type Props = TeamControls & {
  models: AiModel[];
  projects: AiChatGroup[];
  room: TeamRoom;
  synced: boolean;
  drafts: Map<string, TeamDraft>;
  positions: CompanionLocations;
  attention?: { messageId: string; taskId: string | null } | undefined;
  onAttention?: () => void;
  onEdit: () => void;
};

export function TeamRoomWindow({ room, synced, data, drafts, positions, models, projects, act, pending, onEdit, attention, onAttention }: Props) {
  const visible = useWorkspaceVisible();
  const statusBar = useStatusBarTargets("/ai/chat", visible && synced)?.right;
  const [draft] = useState(() => roomDraft(drafts, room));
  const [panel, setPanel] = useState(() => panelOf(draft.panel));
  const [wide, setWide] = useState(draft.expanded ?? false);
  const [{ turnId }, setSelection] = useState({ turnId: draft.turnId ?? null });
  const [search, setSearch] = useState(false);
  const [member, setMember] = useState<TeamMember>();
  const [outbox, setOutbox] = useState<Outgoing>();
  const [preview, setPreview] = useState<TeamFile>();
  const [source, setSource] = useState<TeamFile["source"] | "all">("all");
  const [fileLocation, setFileLocation] = useState<TeamFile>();
  const trigger = useRef<HTMLButtonElement>(null);
  const [jump, setJump] = useState<{ id: string }>();
  const history = useRef<TeamHistoryHandle>(null);
  const composer = useRef<TeamComposerHandle>(null);
  const roster = useMemo(() => room.memberIds.flatMap(id => data.members.find(m => m.id === id) ?? []), [data.members, room.memberIds]);
  const positionsById = useMemo(() => new Map(roster.map(m => [m.id, m.position.trim()])), [roster]);
  const messages = useMemo(() => data.messages.filter(m => m.roomId === room.id && m.generation === room.generation)
    .map(message => {
      const author = message.author;
      if (!author || author.position.trim()) return message;
      const position = positionsById.get(author.id);
      return position ? { ...message, author: { ...author, position } } : message;
    }), [data.messages, room.id, room.generation, positionsById]);
  const turns = useMemo(() => data.turns
    .filter(t => t.roomId === room.id && t.generation === room.generation && t.projectId === room.projectId)
    .map(turn => {
      if (!turn.roster.some(m => !m.position.trim() && positionsById.get(m.id))) return turn;
      return { ...turn, roster: turn.roster.map(m => {
        const position = !m.position.trim() && positionsById.get(m.id);
        return position ? { ...m, position } : m;
      }) };
    }), [data.turns, room.id, room.generation, room.projectId, positionsById]);
  const tasks = useMemo(() => taskVersions(turns), [turns]);
  const executing = tasks.filter(isExecuting);
  const open = panel !== "closed";
  const expanded = open && wide;
  const controls = { act, pending, data: useMemo(() => ({ ...data, messages }), [data, messages]) };
  const switchPanel = (next: RoomPanel) => {
    setPanel(next);
    draft.panel = next;
    if (next === "closed") {
      setWide(false);
      draft.expanded = false;
      requestAnimationFrame(() => trigger.current?.focus({ preventScroll: true }));
    }
  };
  const selectTask = (id: string | null) => {
    draft.turnId = id;
    setSelection({ turnId: id });
  };
  const showTask = (taskId: string) => {
    const task = tasks.find(t => t.taskId === taskId);
    if (!task) { toast.warning("原任务已不可用"); return; }
    draft.filter = "";
    draft.query = "";
    selectTask(task.id);
    switchPanel("tasks");
  };
  const openRunning = () => {
    const matches = taskList(executing, draft.query ?? "", draft.filter ?? "");
    const target = matches.find(t => t.id === turnId) ?? matches[0] ?? executing[0];
    if (!target) return;
    if (!matches.length) {
      draft.query = "";
      draft.filter = "";
    }
    if (target.id !== turnId) draft.jobId = null;
    selectTask(target.id);
    switchPanel("tasks");
  };
  const locate = (id: string) => {
    setSearch(false);
    setWide(false);
    draft.expanded = false;
    setPreview(undefined);
    setJump({ id });
  };
  useEffect(() => {
    if (!attention) return;
    locate(attention.messageId);
    if (attention.taskId) showTask(attention.taskId);
    onAttention?.();
  }, [attention]);
  const locateFile = (file: TeamFile) => {
    if (!teamFileBelongsTo(room, file)) { toast.warning("来源已失效"); return; }
    const task = turns.find(t => t.taskId && t.jobs.some(j => j.runIds.includes(file.artifact?.conversationId ?? "")));
    if (task?.taskId) { showTask(task.taskId); return; }
    const message = messages.find(m => m.fileIds.includes(file.id));
    if (file.source !== "project" && message) { locate(message.id); return; }
    setFileLocation(file);
    setSource(file.source);
    switchPanel("files");
  };
  const showFiles = (initial: TeamFile["source"] | "all" = "all") => {
    setFileLocation(undefined);
    setSource(initial);
    switchPanel("files");
  };
  const insert = (file: TeamFile) => {
    setWide(false);
    draft.expanded = false;
    composer.current?.insert(file);
  };
  const quote = (message: TeamMessage, file?: TeamFile) => composer.current?.quote(message, file);
  useEffect(() => {
    positions.teamPosition = {
      roomId: room.id, revision: data.revision, turnId,
      get jobId() { return turnId ? draft.jobId ?? null : null; },
      get replyId() { return draft.quoteId ?? null; },
      get top() { return draft.top ?? 0; },
      get bottom() { return draft.bottom ?? true; },
    };
  }, [data.revision, draft, positions, room.id, turnId]);
  useEffect(() => {
    if (preview && !data.files.some(file => file.id === preview.id && file.version === preview.version &&
      teamFileBelongsTo(room, file))) setPreview(undefined);
  }, [preview, data.files, room]);
  const panelKey = panel === "usage" ? "info" : panel;
  return <div className="team-workroom" data-expanded={expanded}>
    {statusBar && executing.length > 0 && createPortal(
      <button type="button" className="bottom-status-bar__item bottom-status-bar__toggle ai-chat-agent-status team-running-tasks"
        title="打开当前群的任务记录" onClick={openRunning}>
        <ClipboardList size={14} aria-hidden />{executing.length} 项执行中
      </button>, statusBar)}
    <ResizablePanelGroup orientation="horizontal" className="team-room-split">
      <ResizablePanel id="team-chat" minSize={open ? "20rem" : 0}>
        <section className="team-chat" aria-label={room.name} inert={expanded}>
          <header className="team-room-head team-row">
            <button type="button" className="team-room-title team-row" onClick={() => switchPanel("info")}>
              <strong className="team-ellipsis">{room.name}</strong><small>{roster.length} 位成员</small>
              <span className="team-faces">{roster.map(m => <Portrait key={m.id} member={m} size={25} showName={room.showNames} />)}</span>
            </button>
            <span className="team-grow" />
            <button type="button" title="查找群消息" aria-label="查找群消息" className="icon-button" aria-pressed={search} onClick={() => setSearch(!search)}><Search size={16} /></button>
            <button type="button" title="群信息" aria-label="群信息" className="icon-button" onClick={() => switchPanel("info")}><UsersRound size={16} /></button>
            <button type="button" ref={trigger} aria-expanded={open} className="icon-button" title={open ? "收起右侧栏" : "展开任务面板"}
              aria-label={open ? "收起右侧栏" : "展开任务面板"} onClick={() => switchPanel(open ? "closed" : "tasks")}>
              {open ? <ChevronLeft size={16} /> : <ChevronRight size={16} />}
            </button>
          </header>
          <TeamHistory synced={synced} ref={history} outbox={outbox} draft={draft} room={room} {...controls} messages={messages} turns={turns} tasks={tasks}
            visible={visible && !expanded} search={search} onSearch={setSearch} jump={jump} onQuote={quote}
            onPreview={setPreview} onInsert={insert} onLocate={locateFile} onTask={showTask} />
          <TeamComposer ref={composer} onOutbox={setOutbox} room={room} roster={roster} {...controls} draft={draft} messages={messages}
            onPreview={setPreview} onPick={showFiles} onSent={() => history.current?.bottom()} />
        </section>
      </ResizablePanel>
      {open && <>
        <ResizableHandle className="ai-chat-workspace__divider" aria-label="调整群聊与右栏宽度" disabled={expanded} />
        <ResizablePanel id="team-drawer" minSize="20rem" defaultSize="50%" maxSize="74%">
          <Tabs.Root asChild value={panelKey} onValueChange={value => switchPanel(panelOf(value))}>
          <aside aria-label="群组侧栏" className="team-room-side">
            <header className="team-row team-room-head">
              <div className="team-grow">
                <Tabs.List variant="underline" aria-label="群组面板">
                  {Object.entries(panels).map(([id, label]) => <Tabs.Trigger value={id} key={id} onClick={() => {
                    if (id === "files") { setSource("all"); setFileLocation(undefined); }
                    if (panel === "usage" && id === "info") switchPanel("info");
                  }}>{label}</Tabs.Trigger>)}
                </Tabs.List>
              </div>
              <button type="button" className="icon-button" title={expanded ? "还原面板" : "放大面板"} aria-label={expanded ? "还原面板" : "放大面板"}
                onClick={() => { draft.expanded = !wide; setWide(!wide); }}>
                {expanded ? <Minimize2 size={16} /> : <Maximize2 size={16} />}
              </button>
              <button type="button" className="icon-button" title="关闭面板" aria-label="关闭面板" onClick={() => switchPanel("closed")}><X size={16} /></button>
            </header>
            <Tabs.Content value="info" className="team-side-view">
            {panel === "info" && <TeamRoomInfo {...controls} models={models} projects={projects} room={room} editRoom={onEdit} editMember={setMember}
              openTasks={() => switchPanel("tasks")} openFiles={() => showFiles()} openNotes={() => switchPanel("notes")} openUsage={() => switchPanel("usage")} />}
            {panel === "usage" && <TeamUsage priceControls={controls} turns={turns} room={room} onBack={() => switchPanel("info")} />}
            </Tabs.Content>
            <Tabs.Content value="tasks" className="team-side-view">
            {panel === "tasks" && <TeamTasks {...controls} turns={turns} tasks={tasks} room={room} draft={draft}
              turnId={turnId} onSelect={selectTask} onMessage={locate} onPreview={setPreview} onInsert={insert} />}
            </Tabs.Content>
            <Tabs.Content value="files" className="team-side-view">
            {panel === "files" && <TeamFilePicker locate={fileLocation} {...controls} key={source} room={room} initialSource={source} onPreview={setPreview}
              onInsert={insert} onLocate={locateFile} onClose={() => switchPanel("closed")} />}
            </Tabs.Content>
            <Tabs.Content value="notes" className="team-side-view">
            {panel === "notes" && <TeamNotes {...controls} room={room} onMessage={locate} onTask={showTask} />}
            </Tabs.Content>
          </aside>
          </Tabs.Root>
        </ResizablePanel>
      </>}
    </ResizablePanelGroup>
    {preview && <TeamFilePreview room={room} file={preview} onClose={() => setPreview(undefined)} />}
    {member && <MemberEditor models={models} initial={member} {...controls} onClose={() => setMember(undefined)} />}
  </div>;
}
