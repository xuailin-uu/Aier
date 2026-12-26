import { useQuery } from "@tanstack/react-query";
import { Dialog } from "radix-ui";
import { useState } from "react";

import {
  DropdownMenu, DropdownMenuContent, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuTrigger, Switch,
} from "../../../components/ui";
import { DialogCloseButton } from "../../../components/ui/DialogCloseButton";
import { PageControls } from "../../../components/ui/PageControls";
import { SearchField } from "../../../components/ui/SearchField";
import { skillDisplayName, skillSourceLabel, stripUserSkillPrefix } from "../../../lib/agent/skill-display";
import { commands } from "../../../lib/ipc/bindings";
import { installedPlugins, mcpPickerQueryKey, pageItems } from "../../ai-settings/chat";
import { commandData, errorMessage } from "../../local-terminal/ipc";
import type { TeamMember } from "./team-api";
import "./team-capabilities.css";

const labels = { skillIds: "Skill", mcpPluginIds: "MCP" } as const;
type Field = keyof typeof labels;
type Selection = TeamMember[Field];

export function TeamCapabilities({ member, onChange, disabled }: {
  member: TeamMember; onChange: (member: TeamMember) => void; disabled: boolean;
}) {
  return (["skillIds", "mcpPluginIds"] as const).map(field => {
    const selected = member[field];
    const label = labels[field];
    return <Dialog.Root key={field}>
      <div className="team-member-field">
        <span>{label}</span>
        <div className="team-capability-summary">
          <span>{selected == null ? "全部可用项" : selected.length ? `已选 ${selected.length} 项` : "全部关闭"}</span>
          <Dialog.Trigger className="button button--secondary" aria-label={`管理 ${label}`} disabled={disabled}>
            管理
          </Dialog.Trigger>
        </div>
      </div>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay team-capability-overlay" />
        <Dialog.Content className="dialog-content team-capability-picker">
          <CapabilityEditor field={field} initial={selected ?? null} disabled={disabled}
            onConfirm={ids => onChange({ ...member, [field]: ids })} />
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>;
  });
}

export function toggleCapability(selection: Selection, available: readonly { id: string }[], id: string, checked: boolean) {
  const ids = new Set(selection ?? available.map(item => item.id));
  if (checked) ids.add(id);
  else ids.delete(id);
  return [...ids];
}

function CapabilityEditor({ field, initial, disabled, onConfirm }: {
  field: Field; initial: Selection; disabled: boolean; onConfirm: (selection: Selection) => void;
}) {
  const [selection, setSelection] = useState(initial);
  const [groupId, setGroupId] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [page, setPage] = useState(1);
  const skill = field === "skillIds";
  const label = labels[field];
  const groups = useQuery({
    queryKey: ["ai", "settings-skills", "projects"],
    queryFn: () => commandData(commands.listAiChatGroups()),
    select: items => items.filter(group => group.projectDirectory),
    enabled: skill,
    retry: false,
  });
  const skills = useQuery({
    queryKey: ["ai", "settings-skills", "installed", groupId],
    queryFn: () => commandData(commands.listAiSettingsSkills(groupId)),
    enabled: skill,
    retry: false,
    gcTime: 0,
  });
  const plugins = useQuery({
    queryKey: mcpPickerQueryKey,
    queryFn: ({ signal }) => installedPlugins(signal),
    enabled: !skill,
    retry: false,
    gcTime: 60_000,
  });
  const query = skill ? skills : plugins;
  const project = groups.data?.find(group => group.id === groupId);
  const scope = groupId ? `本机与 ${stripUserSkillPrefix(project?.name ?? "未找到的项目")}` : "本机技能";
  const items = skill
    ? (skills.data ?? []).map(item => ({
      id: item.id, name: skillDisplayName(item.name), source: skillSourceLabel(item.id),
      description: stripUserSkillPrefix(item.description),
    }))
    : (plugins.data ?? []).filter(plugin => plugin.enabled).map(plugin => ({
      id: plugin.id, name: stripUserSkillPrefix(plugin.name), source: plugin.installKind === "remote" ? "远程" : "本地",
      description: stripUserSkillPrefix(plugin.description || plugin.canonicalName),
    }));
  const term = search.trim().toLowerCase();
  const result = pageItems(items.filter(item =>
    [item.id, item.name, item.description, item.source].some(text => text.toLowerCase().includes(term)),
  ), page);
  const selected = selection === null ? null : new Set(selection);
  const count = selected ? items.filter(item => selected.has(item.id)).length : items.length;
  const hidden = selected ? selected.size - count : 0;

  return <>
    <div className="dialog-heading">
      <Dialog.Title>管理 {label}</Dialog.Title>
      <DialogCloseButton aria-label={`关闭 ${label} 管理`} />
    </div>
    <Dialog.Description className="team-capability-hint">
      {skill
        ? "全选会自动包含新技能。首次调整只保留当前范围的选中项，可切换项目继续添加。不同项目中相同 ID 的技能共用开关。"
        : "全选会跟随全局启用的服务。自定义后，智能体只能调用所选服务，不能管理全局插件。"}
    </Dialog.Description>
    <div className="team-row">
      <SearchField aria-label={`搜索 ${label}`} placeholder={`搜索 ${label} 名称或描述`}
        value={search} onValueChange={value => { setSearch(stripUserSkillPrefix(value)); setPage(1); }} />
      {skill && !!groups.data?.length && <DropdownMenu>
        <DropdownMenuTrigger className="button button--secondary" aria-label="技能范围" title={scope}>
          <span className="team-ellipsis">{scope}</span>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuRadioGroup value={groupId ?? "local"} onValueChange={id => {
            setGroupId(id === "local" ? null : id);
            setPage(1);
          }}>
            <DropdownMenuRadioItem value="local" indicator="check">本机技能</DropdownMenuRadioItem>
            {groups.data.map(group => <DropdownMenuRadioItem value={group.id} key={group.id} indicator="check">
              本机与 {stripUserSkillPrefix(group.name)}
            </DropdownMenuRadioItem>)}
          </DropdownMenuRadioGroup>
        </DropdownMenuContent>
      </DropdownMenu>}
    </div>
    {skill && groups.isError && <div role="alert">
      无法读取项目列表。{stripUserSkillPrefix(errorMessage(groups.error))}
      <button type="button" className="team-link" onClick={() => void groups.refetch()}>重试</button>
    </div>}
    <div className="team-row team-capability-tools">
      <span className="team-grow" role="status">
        {query.isSuccess && <>{selected ? "已选" : "全选"} {count} / {items.length}{hidden > 0 && `，另有 ${hidden} 项不在当前范围`}</>}
      </span>
      <button className="team-link" type="button" disabled={disabled || selection === null} onClick={() => setSelection(null)}>全选</button>
      <button className="team-link" type="button" disabled={disabled || selection?.length === 0} onClick={() => setSelection([])}>清空</button>
    </div>
    <div className="team-scroll team-capability-list" key={JSON.stringify([term, groupId, result.currentPage])}>
      {query.isPending ? <p className="team-empty" role="status">正在读取 {label}…</p>
        : query.isError ? <div className="team-empty" role="alert">
          {stripUserSkillPrefix(errorMessage(query.error))}
          <button type="button" className="team-link" onClick={() => void query.refetch()}>重试</button>
        </div>
        : !result.items.length ? <p className="team-empty" role="status">
          {term ? "没有匹配项" : skill ? "当前范围暂无已安装的技能" : "暂无已启用的 MCP 服务"}
        </p>
        : result.items.map(item => <label className="team-row team-capability-item" key={item.id}>
          <span className="team-grow">
            <span className="team-row">
              <span className="team-ellipsis" title={skill ? skillDisplayName(item.id) : item.name}>{item.name}</span>
              <small>{item.source}</small>
            </span>
            <small className="team-ellipsis" title={item.description}>{item.description || skillDisplayName(item.id)}</small>
          </span>
          <Switch aria-label={`${item.name} · ${item.source}`} disabled={disabled} checked={selected?.has(item.id) ?? true}
            onCheckedChange={checked => setSelection(toggleCapability(selection, items, item.id, checked))} />
        </label>)}
    </div>
    {query.isSuccess && result.pageCount > 1 && <PageControls
      previous={{ disabled: result.currentPage === 1, onClick: () => setPage(result.currentPage - 1) }}
      next={{ disabled: result.currentPage === result.pageCount, onClick: () => setPage(result.currentPage + 1) }}>
      {result.currentPage} / {result.pageCount}
    </PageControls>}
    <div className="dialog-actions">
      <Dialog.Close type="button" className="button button--secondary">取消</Dialog.Close>
      <Dialog.Close type="button" className="button button--primary" disabled={disabled}
        onClick={() => onConfirm(selection)}>确定</Dialog.Close>
    </div>
  </>;
}
