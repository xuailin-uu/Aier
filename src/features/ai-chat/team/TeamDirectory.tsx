import { useChatOwner } from "../chat-view";
import { ArrowLeft, Plus, X } from "lucide-react";
import { Dialog } from "radix-ui";
import { useState, type ReactNode } from "react";

import { SearchField } from "../../../components/ui/SearchField";
import { DialogCloseButton } from "../../../components/ui/DialogCloseButton";
import {
  ConfirmDialog, DropdownMenu, DropdownMenuContent, DropdownMenuRadioGroup, DropdownMenuRadioItem,
  DropdownMenuTrigger, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch,
} from "../../../components/ui";
import type { AiChatGroup, AiModel } from "../../../lib/ipc/bindings";
import { AgentModelSelector, AiEntityIcon } from "../../ai-settings/chat";
import { PromptMetadataTable } from "../../prompts/metadata";
import { TeamCapabilities } from "./TeamCapabilities";
import type { TeamMember, TeamRoom, TeamState, useTeam } from "./team-api";
import "../schedules.css";

export type TeamControls = Pick<ReturnType<typeof useTeam>, "act" | "pending"> & { data: TeamState };
type MemberControls = TeamControls & { models: AiModel[] };

const portraits = Object.values(import.meta.glob<string>("./avatars/*.svg", { eager: true, import: "default" }));

export function Portrait({ member }: { member: TeamMember }) {
  return <img className="team-avatar" data-tint={parseInt(member.id.slice(0, 8), 16) % 4} src={portraits[parseInt(member.id.slice(0, 8), 16) % portraits.length]}
    alt="" title={member.name} draggable={false} />;
}

function Editor({ title, onClose, onSave, valid, pending, children, onDelete }: {
  title: string; onClose: () => void; onSave: () => Promise<void>; valid: boolean; pending: boolean;
  children: ReactNode; onDelete?: () => Promise<void>;
}) {
  const [confirm, setConfirm] = useState(false);
  useChatOwner(true);
  return <Dialog.Root open onOpenChange={open => { if (!open && !pending) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content ai-chat-dialog team-editor" aria-describedby={undefined}>
        <form onSubmit={event => {
          event.preventDefault();
          if (valid && !pending) void onSave().then(onClose, () => {});
        }}>
          <div className="dialog-heading">
            <Dialog.Title>{title}</Dialog.Title>
            <DialogCloseButton aria-label="关闭" disabled={pending} />
          </div>
          {children}
          <div className="dialog-actions">
            {onDelete && <button type="button" className="button button--destructive" disabled={pending}
              onClick={() => setConfirm(true)}>删除</button>}
            <Dialog.Close type="button" className="button button--secondary" disabled={pending}>取消</Dialog.Close>
            <button type="submit" className="button button--primary" disabled={!valid || pending}>保存</button>
          </div>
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
        <DropdownMenuRadioItem value="" indicator="check">{empty}</DropdownMenuRadioItem>
        {categories.map(category => <DropdownMenuRadioItem key={category} value={category} indicator="check">
          <span className="team-ellipsis" title={category}>{category}</span>
        </DropdownMenuRadioItem>)}
      </DropdownMenuRadioGroup>
    </DropdownMenuContent>
  </DropdownMenu>;
}

function MemberEditor({ data, models, act, pending, initial, onClose }: MemberControls & {
  initial?: TeamMember | undefined; onClose: () => void;
}) {
  const [member, setMember] = useState<TeamMember>(() => initial ?? {
    id: crypto.randomUUID(), name: "", role: "", category: "", manual: false, skillIds: null, mcpPluginIds: null,
    modelId: models.find(m => m.isDefault)?.id ?? "",
  });
  const [picker, setPicker] = useState(false);
  const selected = models.find(m => m.id === member.modelId);
  return <Editor title={initial ? "编辑智能体" : "新建智能体"} pending={pending} onClose={onClose}
    valid={!!(member.name.trim() && selected)}
    onSave={() => act({ kind: "saveMember", member: { ...member, name: member.name.trim(), role: member.role.trim() } })}
    {...(initial && { onDelete: () => act({ kind: "deleteMember", memberId: initial.id }) })}>
    <div className="team-member-fields">
      <div className="team-member-field"><span>头像</span><Portrait member={member} /></div>
      <label className="team-member-field field-label">
        <span>名称<span className="field-required" aria-hidden="true">*</span></span>
        <input autoFocus required aria-label="名称" disabled={pending} value={member.name}
          onChange={event => setMember({ ...member, name: event.target.value })} />
      </label>
      <div className="team-member-field">
        <span>分类</span>
        <CategorySelect value={member.category} categories={data.categories} disabled={pending}
          onChange={category => setMember({ ...member, category })} empty="未分类" />
      </div>
      <label className="team-member-field field-label">
        <span>身份与职责</span>
        <textarea rows={4} value={member.role} disabled={pending}
          placeholder="例如：产品研究员，负责访谈、归纳用户反馈和核实证据。"
          onChange={event => setMember({ ...member, role: event.target.value })} />
      </label>
      <div className="team-member-field">
        <span>执行模型<span className="field-required" aria-hidden="true">*</span></span>
        <div>
          <AgentModelSelector title="执行模型" models={models} value={selected?.id ?? null} open={picker}
            onOpenChange={setPicker} disabled={pending || !models.length} allowInherit={false}
            onSelect={id => { if (id) setMember({ ...member, modelId: id }); setPicker(false); }} />
          {member.modelId && !selected && !!models.length && <small>原模型不可用，请重新选择。</small>}
        </div>
      </div>
      <TeamCapabilities member={member} onChange={setMember} disabled={pending} />
      <label className="team-member-field">
        <span>手动接单</span>
        <Switch checked={member.manual} disabled={pending} onCheckedChange={manual => setMember({ ...member, manual })} />
      </label>
    </div>
  </Editor>;
}

export function RoomEditor({ data, models, projects, initial, act, pending, onClose, onSaved, onDeleted }: MemberControls & {
  projects: AiChatGroup[]; initial: TeamRoom | null; onClose: () => void; onSaved: (id: string) => void; onDeleted: (id: string) => void;
}) {
  const [room, setRoom] = useState<TeamRoom>(() => initial ?? {
    id: crypto.randomUUID(), name: "", memberIds: [], projectId: null, leaderId: "", roles: {},
  });
  const [creating, setCreating] = useState(false);
  const roster = data.members.filter(m => room.memberIds.includes(m.id));
  const leader = roster.length === 1 ? roster[0]!.id : room.leaderId;
  const valid = !!room.name.trim() && roster.some(m => m.id === leader) && roster.length === room.memberIds.length;
  const toggle = (id: string) => {
    const memberIds = room.memberIds.includes(id) ? room.memberIds.filter(x => x !== id) : [...room.memberIds, id];
    setRoom({ ...room, memberIds, leaderId: memberIds.includes(room.leaderId) ? room.leaderId : "" });
  };
  return <>
    <Editor title={initial ? "群组设置" : "新建群组"} onClose={onClose} valid={valid} pending={pending}
      {...(initial && { onDelete: () => act({ kind: "deleteRoom", roomId: initial.id }).then(() => onDeleted(initial.id)) })}
      onSave={async () => {
        const roles = Object.fromEntries(Object.entries(room.roles)
          .filter(([id, role]) => room.memberIds.includes(id) && role.trim()));
        await act({ kind: "saveRoom", room: { ...room, name: room.name.trim(), leaderId: leader, roles } });
        onSaved(room.id);
      }}>
      <label className="field-label">群组名称<input autoFocus value={room.name}
        onChange={event => setRoom({ ...room, name: event.target.value })} /></label>
      <div className="field-label">所属项目
        <Select value={room.projectId ?? "none"} onValueChange={value => setRoom({ ...room, projectId: value === "none" ? null : value })}>
          <SelectTrigger aria-label="所属项目"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="none">不关联项目</SelectItem>
            {projects.map(project => <SelectItem key={project.id} value={project.id}>{project.name}</SelectItem>)}
          </SelectContent>
        </Select>
      </div>
      <div className="team-row"><strong className="team-grow">选择成员 · {roster.length}</strong>
        <button type="button" className="team-link" onClick={() => setCreating(true)}><Plus size={14} />创建智能体</button>
      </div>
      <div className="team-picker">
        {data.members.map(m => <label key={m.id} className="team-row">
          <Portrait member={m} /><span className="team-grow">{m.name}<small className="team-ellipsis">{m.role}</small></span>
          <input type="checkbox" checked={room.memberIds.includes(m.id)} onChange={() => toggle(m.id)} />
        </label>)}
      </div>
      {!!roster.length && <div className="field-label">主控智能体
        <Select value={leader} disabled={roster.length === 1} onValueChange={leaderId => setRoom({ ...room, leaderId })}>
          <SelectTrigger aria-label="主控智能体"><SelectValue placeholder="请选择主控智能体" /></SelectTrigger>
          <SelectContent>{roster.map(m => <SelectItem key={m.id} value={m.id}>{m.name}</SelectItem>)}</SelectContent>
        </Select>
      </div>}
      {!!roster.length && <details>
        <summary>群内职责 · 留空沿用全局档案</summary>
        {roster.map(m => <label className="field-label" key={m.id}>{m.name}
          <textarea rows={2} placeholder={m.role} value={room.roles[m.id] ?? ""}
            onChange={e => setRoom({ ...room, roles: { ...room.roles, [m.id]: e.target.value } })} />
        </label>)}
      </details>}
    </Editor>
    {creating && <MemberEditor data={data} models={models} act={act} pending={pending} onClose={() => setCreating(false)} />}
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
  const active = data.turns.flatMap(turn => turn.jobs.filter(job => ["running", "waiting"].includes(job.status)));
  const filtered = data.members.filter(m => (!category || category === m.category)
    && [m.name, m.role, m.category, models.find(model => model.id === m.modelId)?.displayName]
      .some(field => field?.toLowerCase().includes(query.trim().toLowerCase())));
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
    <div className="team-grid">
      {filtered.map(m => {
        const rooms = data.rooms.filter(r => r.memberIds.includes(m.id));
        const model = models.find(candidate => candidate.id === m.modelId);
        return <button key={m.id} className="team-card" onClick={() => setEdit(m)} aria-label={`编辑智能体 ${m.name}`}>
          <span className="team-row"><Portrait member={m} /><strong className="team-grow team-ellipsis">{m.name}</strong>
            {m.category && <small className="team-ellipsis" title={m.category}>{m.category}</small>}
          </span>
          <span className="team-role">{m.role}</span>
          <small className="team-row">
            {model && <AiEntityIcon icon={model.icon} kind="model" modelId={model.modelId} providerIcon={model.providerIcon} />}
            <span className="team-grow team-ellipsis">{model?.displayName ?? "模型不可用"}</span>
            {rooms.length} 个群组
            {active.some(job => job.memberId === m.id) && <strong>参与中</strong>}
          </small>
        </button>;
      })}
    </div>
    {edit && <MemberEditor data={data} models={models} act={act} pending={pending}
      initial={edit === "new" ? undefined : edit} onClose={() => setEdit(null)} />}
  </section>;
}
