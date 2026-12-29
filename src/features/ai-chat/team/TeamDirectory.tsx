import { useChatOwner } from "../chat-view";
import { ArrowLeft, ChevronRight, Plus, X } from "lucide-react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Dialog } from "radix-ui";
import { useRef, useState, type ReactNode } from "react";

import { SearchField } from "../../../components/ui/SearchField";
import { DialogCloseButton } from "../../../components/ui/DialogCloseButton";
import {
  ConfirmDialog, DropdownMenu, DropdownMenuContent, DropdownMenuRadioGroup, DropdownMenuRadioItem,
  DropdownMenuTrigger, Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from "../../../components/ui";
import type { AiChatGroup, AiModel } from "../../../lib/ipc/bindings";
import { AgentModelSelector, AiEntityIcon } from "../../ai-settings/chat";
import { PromptMetadataTable } from "../../prompts/metadata";
import { TeamCapabilities } from "./TeamCapabilities";
import { AvatarPicker, MemberIdentity, MemberProfile, Portrait, memberLabel } from "./TeamProfile";
import type { TeamMember, TeamRoom, TeamState, useTeam } from "./team-api";
import { memberOption } from "./team-mentions";
import "../schedules.css";
import "./team-directory.css";

export { Portrait, memberLabel };

export type TeamControls = Pick<ReturnType<typeof useTeam>, "act" | "pending"> & { data: TeamState };
type MemberControls = TeamControls & { models: AiModel[] };

export function Editor({ title, onClose, onSave, valid, pending, children, onDelete }: {
  title: string; onClose: () => void; onSave: () => Promise<void>; valid: boolean; pending: boolean;
  children: ReactNode; onDelete?: () => Promise<void>;
}) {
  const [confirm, setConfirm] = useState(false);
  const [opener] = useState(() => typeof document === "undefined" ? null : document.activeElement);
  useChatOwner(true);
  return <Dialog.Root open onOpenChange={open => { if (!open && !pending) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay team-editor-overlay" />
      <Dialog.Content className="dialog-content ai-chat-dialog team-editor" aria-describedby={undefined}
        onCloseAutoFocus={event => {
          if (opener instanceof HTMLElement && opener.isConnected) {
            event.preventDefault();
            opener.focus();
          }
        }}>
        <form onSubmit={event => {
          event.preventDefault();
          if (valid && !pending) void onSave().then(onClose, () => {});
        }}>
          <div className="dialog-heading">
            <Dialog.Title>{title}</Dialog.Title>
            <DialogCloseButton aria-label="关闭" disabled={pending} />
          </div>
          <div className="team-profile-fields team-scroll">{children}</div>
          <footer className="dialog-actions">
            {onDelete && <button type="button" className="button button--destructive" disabled={pending}
              onClick={() => setConfirm(true)}>删除</button>}
            <Dialog.Close type="button" className="button button--secondary" disabled={pending}>取消</Dialog.Close>
            <button type="submit" className="button button--primary" disabled={!valid || pending}>保存</button>
          </footer>
        </form>
        {onDelete && <ConfirmDialog open={confirm} pending={pending} onOpenChange={setConfirm}
          title="确认删除？" description="删除后无法恢复，请确认已保留需要的记录。"
          onConfirm={() => onDelete().then(onClose, () => {})} />}
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}

function CategorySelect({ value, categories, onChange, empty, disabled }: {
  value: string; categories: string[]; onChange: (category: string) => void; empty: string; disabled?: boolean;
}) {
  return <DropdownMenu>
    <DropdownMenuTrigger asChild disabled={disabled}>
      <button type="button" className="button button--secondary team-category" aria-label="分类" title={value || empty}>
        <span className="team-ellipsis">{value || empty}</span>
      </button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="start" className="prompt-scroll-surface team-category-options">
      <DropdownMenuRadioGroup value={value} onValueChange={onChange}>
        <DropdownMenuRadioItem value="">{empty}</DropdownMenuRadioItem>
        {categories.map(category => <DropdownMenuRadioItem key={category} value={category}>
          <span className="team-ellipsis" title={category}>{category}</span>
        </DropdownMenuRadioItem>)}
      </DropdownMenuRadioGroup>
    </DropdownMenuContent>
  </DropdownMenu>;
}

export function MemberEditor({ data, models, act, pending, initial, onClose, onSaved }: MemberControls & {
  initial?: TeamMember | undefined; onClose: () => void; onSaved?: (memberId: string) => void;
}) {
  const [member, setMember] = useState<TeamMember>(() => initial ?? {
    id: crypto.randomUUID(), name: "", position: "", role: "", avatar: "", category: "",
    style: "自然均衡", customStyle: "", skillIds: null, mcpPluginIds: null,
    modelId: models.find(m => m.isDefault)?.id ?? "",
  });
  const [picker, setPicker] = useState(false);
  const selected = models.find(m => m.id === member.modelId);
  const positionRequired = !initial || !!initial.position.trim();
  const valid = !!(member.name.trim() && selected && (!positionRequired || member.position.trim())
    && (member.style !== "自定义" || member.customStyle.trim()));
  return <Editor title={initial ? "编辑智能体" : "新建智能体"} pending={pending} onClose={onClose}
    valid={valid}
    onSave={async () => {
      await act({ kind: "saveMember", member: { ...member, name: member.name.trim(), position: member.position.trim() } });
      onSaved?.(member.id);
    }}
    {...(initial && { onDelete: () => act({ kind: "deleteMember", memberId: initial.id }) })}>
    <MemberProfile member={member} onChange={setMember} disabled={pending} positionRequired={positionRequired} />
    <div className="team-profile-pair team-model-category">
      <div className="field-label">
        <span>执行模型<span className="field-required" aria-hidden="true">*</span></span>
        <AgentModelSelector title="执行模型" models={models} value={selected?.id ?? null} open={picker}
          onOpenChange={setPicker} disabled={pending || !models.length} allowInherit={false}
          onSelect={id => { if (id) setMember({ ...member, modelId: id }); setPicker(false); }} />
        {member.modelId && !selected && !!models.length && <small role="alert">原模型不可用，请重新选择。</small>}
      </div>
      <div className="field-label">
        <span>分类</span>
        <CategorySelect value={member.category} categories={data.categories} disabled={pending}
          onChange={category => setMember({ ...member, category })} empty="未分类" />
      </div>
    </div>
    <TeamCapabilities member={member} onChange={setMember} disabled={pending} />
  </Editor>;
}

export function MemberList({ members, children }: {
  members: TeamMember[]; children: (member: TeamMember) => ReactNode;
}) {
  const scroll = useRef<HTMLDivElement>(null);
  const list = useVirtualizer({
    count: members.length, getScrollElement: () => scroll.current, getItemKey: index => members[index]!.id,
    estimateSize: () => 54, overscan: 3,
  });
  return <div className="team-members team-scroll" role="list" ref={scroll}>
    <div style={{ height: list.getTotalSize() }}>
      {list.getVirtualItems().map(row => <div key={row.key} data-index={row.index} ref={list.measureElement}
        role="listitem" aria-setsize={members.length} aria-posinset={row.index + 1}
        style={{ transform: `translateY(${row.start}px)` }}>
        {children(members[row.index]!)}
      </div>)}
    </div>
  </div>;
}


export function RoomEditor({ data, models, projects, initial, act, pending, onClose, onSaved, onDeleted }: MemberControls & {
  projects: AiChatGroup[]; initial: TeamRoom | null; onClose: () => void; onSaved: (id: string) => void; onDeleted: (id: string) => void;
}) {
  const [room, setRoom] = useState<TeamRoom>(() => initial ?? {
    id: crypto.randomUUID(), name: "", avatar: "", about: "", memberIds: [], projectId: null, leaderId: "", roles: {},
    showNames: true, notice: "仅重要消息", version: 0, generation: 0,
  });
  const [creating, setCreating] = useState(false);
  const selected = new Set(room.memberIds);
  const roster = data.members.filter(member => selected.has(member.id));
  const leader = roster.length === 1 ? roster[0]!.id : room.leaderId;
  const valid = !!room.name.trim() && selected.has(leader) && roster.length === room.memberIds.length;
  const toggle = (id: string) => {
    const memberIds = selected.has(id) ? room.memberIds.filter(x => x !== id) : [...room.memberIds, id];
    setRoom({ ...room, memberIds, leaderId: memberIds.includes(room.leaderId) ? room.leaderId : "" });
  };
  return <>
    <Editor title={initial ? "编辑群组" : "新建群组"} onClose={onClose} valid={valid} pending={pending}
      {...(initial && { onDelete: () => act({ kind: "deleteRoom", roomId: initial.id }).then(() => onDeleted(initial.id)) })}
      onSave={async () => {
        const roles = Object.fromEntries(Object.entries(room.roles).filter(([id, role]) => selected.has(id) && role.trim()));
        await act({ kind: "saveRoom", room: { ...room, name: room.name.trim(), leaderId: leader, roles } });
        onSaved(room.id);
      }}>
      <AvatarPicker room profile={room} disabled={pending} onChange={avatar => setRoom({ ...room, avatar })} />
      <label className="field-label">
        <span>群名称<span className="field-required" aria-hidden="true">*</span></span>
        <input autoFocus required aria-label="群名称" disabled={pending} value={room.name}
          onChange={event => setRoom({ ...room, name: event.target.value })} />
      </label>
      <div className="field-label">关联项目
        <Select value={room.projectId ?? "none"} disabled={pending}
          onValueChange={value => setRoom({ ...room, projectId: value === "none" ? null : value })}>
          <SelectTrigger aria-label="关联项目"><SelectValue placeholder="项目不可用" /></SelectTrigger>
          <SelectContent>
            <SelectItem value="none">不关联项目</SelectItem>
            {projects.map(project => <SelectItem key={project.id} value={project.id}>{project.name}</SelectItem>)}
          </SelectContent>
        </Select>
        {initial && room.projectId !== initial.projectId && <small role="status">更换项目后，将按新项目重新核对任务和文件权限。</small>}
      </div>
      <label className="field-label">群介绍
        <textarea aria-label="群介绍" className="team-scroll" rows={3} value={room.about} disabled={pending}
          onChange={event => setRoom({ ...room, about: event.target.value })} />
      </label>
      <div className="team-row team-roster-actions">
        <span className="team-grow">群成员 · {roster.length}{roster.length > 1 && !leader && " · 请选择主控"}</span>
        <button type="button" className="team-link" disabled={pending} onClick={() => setCreating(true)}>
          <Plus size={14} />创建智能体
        </button>
      </div>
      <MemberList members={data.members}>{member => <div className="team-row team-directory-entry">
        <label className="team-row team-grow">
          <input type="checkbox" aria-label={memberOption(member, data.members, room.showNames)} checked={selected.has(member.id)} disabled={pending}
            onChange={() => toggle(member.id)} />
          <MemberIdentity member={member} showName={room.showNames} />
        </label>
        {selected.has(member.id) && (member.id === leader
          ? <span className="team-leader-badge">主控</span>
          : <button type="button" className="team-link" disabled={pending}
            aria-description={memberOption(member, data.members, room.showNames)} onClick={() => setRoom({ ...room, leaderId: member.id })}>设为主控</button>)}
      </div>}</MemberList>
      {!!roster.length && <details className="team-role-overrides">
        <summary><ChevronRight size={15} />群内职责 · 留空沿用全局档案</summary>
        <MemberList members={roster}>{member => <label className="field-label">
          <span className="team-row"><MemberIdentity member={member} showName={room.showNames} /></span>
          <textarea className="team-scroll" disabled={pending} rows={2} aria-label={`${memberOption(member, data.members, room.showNames)}的群内职责`}
            placeholder={member.role} value={room.roles[member.id] ?? ""}
            onChange={event => setRoom({ ...room, roles: { ...room.roles, [member.id]: event.target.value } })} />
        </label>}</MemberList>
      </details>}
    </Editor>
    {creating && <MemberEditor data={data} models={models} act={act} pending={pending}
      onSaved={toggle} onClose={() => setCreating(false)} />}
  </>;
}

function Categories({ data, pending, act, onClose }: TeamControls & { onClose: () => void }) {
  const [query, setQuery] = useState("");
  const counts = new Map<string, number>();
  for (const member of data.members) counts.set(member.category, (counts.get(member.category) ?? 0) + 1);
  return <div className="team-categories prompt-scroll-surface">
    <PromptMetadataTable
      kind="teamCategory"
      items={data.categories.map(name => ({ id: name, name }))}
      counts={counts}
      query={query}
      busy={pending}
      toolbar={<>
        <SearchField type="search" aria-label="搜索分类" placeholder="搜索分类" value={query} onValueChange={setQuery} />
        <button type="button" className="button button--secondary" disabled={pending} onClick={onClose}>
          <ArrowLeft size={16} aria-hidden="true" />返回团队
        </button>
      </>}
      onCommit={action => act({
        kind: "category", from: action.type === "create" ? "" : action.id, to: action.type === "delete" ? "" : action.name,
      })}
    />
  </div>;
}

export function TeamDirectory({ data, models, pending, act, onClose }: MemberControls & { onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("");
  const [categories, setCategories] = useState(false);
  const [edit, setEdit] = useState<TeamMember | "new" | null>(null);
  if (categories) return <Categories data={data} act={act} pending={pending} onClose={() => {
    if (!data.categories.includes(category)) setCategory("");
    setCategories(false);
  }} />;
  const active = new Set(data.turns.flatMap(turn => turn.jobs
    .filter(job => ["running", "waiting"].includes(job.status)).map(job => job.memberId)));
  const term = query.trim().toLowerCase();
  const filtered = data.members.filter(m => (!category || category === m.category)
    && (!term || [m.name, m.position, m.role, m.category, m.style, models.find(model => model.id === m.modelId)?.displayName]
      .some(field => field?.toLowerCase().includes(term))));
  return <section className="team-hub" aria-label="智能体团队">
    <header>
      <h1>智能体团队 <small>{data.members.length}</small></h1>
      <button type="button" className="button button--secondary" onClick={() => setCategories(true)}>分类管理</button>
      <CategorySelect value={category} onChange={setCategory} categories={data.categories} empty="全部分类" />
      <SearchField
        type="search"
        aria-label="搜索智能体"
        placeholder="搜索智能体"
        value={query}
        onValueChange={setQuery}
      />
      <button type="button" className="button button--primary" onClick={() => setEdit("new")}><Plus size={16} />新建智能体</button>
      <button className="icon-button" aria-label="关闭团队管理" title="关闭" onClick={onClose}><X size={16} /></button>
    </header>
    {!filtered.length && <p className="team-empty">{data.members.length ? "没有符合条件的智能体" : "先新建智能体，再选择成员组成群组。"}</p>}
    <MemberList members={filtered}>{member => {
      const model = models.find(candidate => candidate.id === member.modelId);
      const roomCount = data.rooms.filter(room => room.memberIds.includes(member.id)).length;
      return <button className="team-row team-directory-entry" type="button" onClick={() => setEdit(member)}
        aria-label={`编辑智能体 ${memberOption(member, data.members, true)}`}>
        <MemberIdentity member={member} />
        {member.category && <small className="team-ellipsis" title={member.category}>{member.category}</small>}
        <span className="team-grow" />
        {active.has(member.id) && <span className="team-working">参与中</span>}
        {model && <AiEntityIcon icon={model.icon} kind="model" modelId={model.modelId} providerIcon={model.providerIcon} />}
        <small className="team-ellipsis">{model?.displayName ?? "模型不可用"}</small>
        <small>{roomCount} 个群组</small>
        <small>{member.style}</small>
        <ChevronRight size={15} aria-hidden="true" />
      </button>;
    }}</MemberList>
    {edit && <MemberEditor data={data} models={models} act={act} pending={pending}
      initial={edit === "new" ? undefined : edit} onClose={() => setEdit(null)} />}
  </section>;
}
