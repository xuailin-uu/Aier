import { Bot, Crown, Pencil, Plus, Search, Tags, Trash2, X } from "lucide-react";
import { Dialog } from "radix-ui";
import { useState, type ReactNode } from "react";
import {
  ConfirmDialog, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch, TextEntryDialog,
} from "../../../components/ui";
import type { AiChatGroup, AiModel } from "../../../lib/ipc/bindings";
import { AgentModelSelector } from "../../ai-settings/chat";
import type { TeamMember, TeamRoom, TeamState, useTeam } from "./team-api";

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
            <Dialog.Close className="icon-button" aria-label="关闭" type="button" disabled={pending}><X size={16} /></Dialog.Close>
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

function CategorySelect({ value, categories, onChange, empty }: {
  value: string; categories: string[]; onChange: (category: string) => void; empty: string;
}) {
  return <Select value={String(categories.indexOf(value))} onValueChange={index => onChange(categories[Number(index)] ?? "")}>
    <SelectTrigger size="sm" aria-label="分类"><SelectValue /></SelectTrigger>
    <SelectContent>
      <SelectItem value="-1">{empty}</SelectItem>
      {categories.map((category, i) => <SelectItem key={category} value={String(i)}>{category}</SelectItem>)}
    </SelectContent>
  </Select>;
}

function MemberEditor({ data, models, act, pending, initial, onClose }: MemberControls & {
  initial?: TeamMember | undefined; onClose: () => void;
}) {
  const [member, setMember] = useState<TeamMember>(() => initial ?? {
    id: crypto.randomUUID(), name: "", role: "", category: "", manual: false, modelId: models.find(m => m.isDefault)?.id ?? "",
  });
  const [picker, setPicker] = useState(false);
  const selected = models.find(m => m.id === member.modelId);
  return <Editor title={initial ? "编辑智能体" : "新建智能体"} pending={pending} onClose={onClose}
    valid={!!(member.name.trim() && selected)}
    onSave={() => act({ kind: "saveMember", member: { ...member, name: member.name.trim(), role: member.role.trim() } })}
    {...(initial && { onDelete: () => act({ kind: "deleteMember", memberId: initial.id }) })}>
    <div className="team-row">
      <Portrait member={member} />
      <label className="field-label team-grow">名称<input autoFocus value={member.name}
        onChange={event => setMember({ ...member, name: event.target.value })} /></label>
      <div className="field-label">分类<CategorySelect value={member.category} categories={data.categories}
        onChange={category => setMember({ ...member, category })} empty="未分类" /></div>
    </div>
    <label className="field-label">身份与职责<textarea rows={4} value={member.role}
      placeholder="例如：产品研究员，负责访谈、归纳用户反馈和核实证据。"
      onChange={event => setMember({ ...member, role: event.target.value })} /></label>
    <div className="field-label">执行模型
      <AgentModelSelector title="执行模型" models={models} value={selected?.id ?? null} open={picker}
        onOpenChange={setPicker} disabled={pending || !models.length} allowInherit={false}
        onSelect={id => { if (id) setMember({ ...member, modelId: id }); setPicker(false); }} />
      {!models.length && <small>请先在 AI 设置中添加对话模型。</small>}
      {member.modelId && !selected && <small>原模型不可用，请重新选择。</small>}
    </div>
    <label className="team-row"><Switch checked={member.manual} onCheckedChange={manual => setMember({ ...member, manual })} />手动接单</label>
    <small>自动使用可用的工具、Skill 和 MCP。需要审批的操作仍会请求确认。</small>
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
  const [edit, setEdit] = useState<string | null>(null);
  const [remove, setRemove] = useState("");
  return <Dialog.Root open onOpenChange={open => { if (!open && !pending) onClose(); }}>
    <Dialog.Portal><Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content dialog-content--small team-editor" aria-describedby={undefined}>
        <div className="dialog-heading">
          <Dialog.Title>分类管理</Dialog.Title>
          <Dialog.Close className="icon-button" aria-label="关闭"><X size={16} /></Dialog.Close>
        </div>
        {data.categories.map(category => <div key={category} className="team-row">
          <span className="team-grow">{category}</span>
          <button className="icon-button team-category-edit" aria-label={`编辑分类 ${category}`} onClick={() => setEdit(category)}><Pencil size={15} /></button>
          <button className="icon-button team-category-delete" aria-label={`删除分类 ${category}`} onClick={() => setRemove(category)}><Trash2 size={15} /></button>
        </div>)}
        <button className="button button--primary" onClick={() => setEdit("")}><Plus size={14}/>新建分类</button>
        <TextEntryDialog open={edit !== null} title={edit ? "编辑分类" : "新建分类"} label="分类名称"
          initialValue={edit ?? ""} pending={pending} onOpenChange={open => { if (!open) setEdit(null); }}
          onConfirm={to => void act({ kind: "category", from: edit ?? "", to }).then(() => setEdit(null), () => {})} />
        <ConfirmDialog open={!!remove} title={`删除分类“${remove}”？`} description="保留分类下的智能体。"
          pending={pending} onOpenChange={open => { if (!open) setRemove(""); }}
          onConfirm={() => act({ kind: "category", from: remove, to: "" }).then(() => setRemove(""), () => {})} />
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}

export function TeamDirectory({ data, models, pending, act, onClose }: MemberControls & { onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("");
  const [categories, setCategories] = useState(false);
  const [edit, setEdit] = useState<TeamMember | "new" | null>(null);
  const active = data.turns.flatMap(turn => turn.jobs.filter(job => ["running", "waiting"].includes(job.status)));
  const filtered = data.members.filter(m => (!category || category === m.category)
    && [m.name, m.role, m.category, models.find(model => model.id === m.modelId)?.displayName]
      .some(field => field?.toLowerCase().includes(query.trim().toLowerCase())));
  return <section className="team-hub" aria-label="智能体团队">
    <header className="team-row">
      <h2 className="team-grow">智能体团队 <small>{data.members.length}</small></h2>
      <button className="team-link" onClick={() => setCategories(true)}><Tags size={15} />分类管理</button>
      <CategorySelect value={category} onChange={setCategory} categories={data.categories} empty="全部分类" />
      <label className="search-field"><Search size={15} /><input aria-label="搜索智能体" placeholder="搜索智能体"
        value={query} onChange={event => setQuery(event.target.value)} /></label>
      <button className="button button--primary" onClick={() => setEdit("new")}><Plus size={15} />新建智能体</button>
      <button className="icon-button" aria-label="关闭团队管理" onClick={onClose}><X size={16} /></button>
    </header>
    {!filtered.length && <p className="team-empty">{data.members.length ? "没有符合条件的智能体" : "先新建智能体，再选择成员组成群组。"}</p>}
    <div className="team-grid">
      {filtered.map(m => {
        const rooms = data.rooms.filter(r => r.memberIds.includes(m.id));
        return <button key={m.id} className="team-card" onClick={() => setEdit(m)} aria-label={`编辑智能体 ${m.name}`}>
          <span className="team-row"><Portrait member={m} /><strong className="team-grow team-ellipsis">{m.name}</strong>
            {m.category && <small>{m.category}</small>}
          </span>
          <span className="team-role">{m.role}</span>
          <small className="team-row"><Bot size={14} />
            <span className="team-grow team-ellipsis">{models.find(model => model.id === m.modelId)?.displayName ?? "模型不可用"}</span>
            {rooms.some(r => r.leaderId === m.id) && <Crown size={14} aria-label="主控" />}
            {rooms.length} 个群组
            {active.some(job => job.memberId === m.id) && <strong>参与中</strong>}
          </small>
        </button>;
      })}
    </div>
    {edit && <MemberEditor data={data} models={models} act={act} pending={pending}
      initial={edit === "new" ? undefined : edit} onClose={() => setEdit(null)} />}
    {categories && <Categories data={data} act={act} pending={pending} onClose={() => { setCategories(false); setCategory(""); }} />}
  </section>;
}
