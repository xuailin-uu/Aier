import {
  usePageValue, useSettingsResidency, useWorkspaceLease, useWorkspaceVisible,
} from "../../lib/workspace-resources";
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { trimPageResults } from "../../lib/page-query-cache";
import { BookOpenText, LoaderCircle, RefreshCw } from "lucide-react";
import { toast } from "sonner";

import { SearchField } from "../../components/ui/SearchField";
import {
  CopyButton,
  ElementButton as Button,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  SettingsEditor,
  SettingsEntry,
} from "../../components/ui";
import { skillDisplayName, skillInvocationLabel, skillSourceLabel, stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { commands, type InstalledSkill } from "../../lib/ipc/bindings";
import { AiSettingsPagination } from "./AiSettingsPagination";
import { pageItems } from "./ai-settings-pagination";
import { commandData, errorMessage } from "./ipc";

export function InstalledSkillsPanel() {
  const path = "/settings/ai/plugins";
  const visible = useWorkspaceVisible();
  const [groupId, setGroupId] = usePageValue<string | null>(path, "group", null);
  const [search, setSearch] = useState("");
  const [page, setPage] = usePageValue(path, "skillsPage", 1);
  const [selected, setSelected] = useState<InstalledSkill | null>(null);
  useSettingsResidency(path, selected ? "selecting" : null);
  useWorkspaceLease(path, search !== "", "dirty");
  const groups = useQuery({
    enabled: visible,
    queryKey: ["ai", "settings-skills", "projects"],
    queryFn: () => commandData(commands.listAiChatGroups()),
    select: (items) => items.filter((group) => group.projectDirectory),
    retry: false,
  });
  const skills = useQuery({
    enabled: visible,
    queryKey: ["ai", "settings-skills", "installed", groupId],
    queryFn: ({ client }) => {
      trimPageResults(client, ["ai", "settings-skills", "installed"]);
      return commandData(commands.listAiSettingsSkills(groupId));
    },
    retry: false,
    gcTime: 60_000,
  });
  const term = search.trim().toLowerCase();
  const filtered = (skills.data ?? []).filter((skill) =>
    [skill.id, skill.name, skill.description, skillSourceLabel(skill.id)].some((text) => text.toLowerCase().includes(term)),
  );
  const result = pageItems(filtered, page);
  const refreshing = skills.isFetching || groups.isFetching;
  return (
    <>
      <div className="settings-filters mcp-plugins__filters">
        <SearchField
          aria-label="搜索已安装的技能"
          placeholder="搜索技能名称、标识或描述"
          value={search}
          onValueChange={value => { setSearch(stripUserSkillPrefix(value)); setPage(1); }}
        />
        <Select
          value={groupId ?? "local"}
          onValueChange={(value) => { setGroupId(value === "local" ? null : value); setPage(1); }}
        >
          <SelectTrigger aria-label="技能范围"><SelectValue /></SelectTrigger>
          <SelectContent align="end">
            <SelectItem value="local">本机技能</SelectItem>
            {groups.data?.map((group) => (
              <SelectItem key={group.id} value={group.id}>本机与项目 · {group.name}</SelectItem>
            ))}
          </SelectContent>
        </Select>
        <button
          type="button"
          aria-label="刷新技能列表"
          title="刷新技能列表"
          className="settings-icon"
          disabled={refreshing}
          onClick={() => { void groups.refetch(); void skills.refetch(); }}
        >
          <RefreshCw size={16} className={refreshing ? "is-spinning" : undefined} />
        </button>
      </div>
      {groups.error && (
        <p className="settings-notice settings-notice--error" role="alert">
          无法读取项目列表。{stripUserSkillPrefix(errorMessage(groups.error))}
        </p>
      )}
      {skills.isPending ? (
        <div className="settings-state" role="status">
          <LoaderCircle className="is-spinning" size={18} />正在读取已安装的技能…
        </div>
      ) : skills.error ? (
        <div className="settings-state" role="alert">
          <p>{stripUserSkillPrefix(errorMessage(skills.error))}</p>
          <Button className="settings-action settings-action--quiet" onClick={() => void skills.refetch()}>重试</Button>
        </div>
      ) : filtered.length === 0 ? (
        <div className="settings-state" role="status">
          <BookOpenText size={26} aria-hidden="true" />
          {term ? "没有符合条件的技能" : "当前范围还没有安装技能"}
        </div>
      ) : (
        <>
          {result.items.map((skill) => (
            <SettingsEntry
              key={skill.id}
              icon={<BookOpenText size={20} />}
              name={skillDisplayName(skill.name)}
              detail={<span title={stripUserSkillPrefix(skill.description)}>
                {stripUserSkillPrefix(skill.description) || skillDisplayName(skill.id)}
              </span>}
              editLabel="查看详情"
              onEdit={() => setSelected(skill)}
            >
              <span className="settings-entry__status">{skillSourceLabel(skill.id)}</span>
            </SettingsEntry>
          ))}
          <AiSettingsPagination
            ariaLabel="已安装的技能分页"
            currentPage={result.currentPage}
            total={filtered.length}
            onCurrentPageChange={setPage}
          />
        </>
      )}
      {selected && (
        <SettingsEditor
          title={skillDisplayName(selected.name)}
          icon={<BookOpenText size={19} />}
          description={skillSourceLabel(selected.id) + " · 已安装的技能"}
          busy={false}
          onClose={() => setSelected(null)}
        >
          <div className="installed-skill-details">
            {selected.description && <p>{stripUserSkillPrefix(selected.description)}</p>}
            <p>{selected.id.startsWith("project/")
              ? "在该项目的智能体对话中输入 $ 选择此技能，也可以复制引用后粘贴。"
              : "在智能体对话中输入 $ 选择此技能，也可以复制引用后粘贴。"}</p>
            <div>
              <code>{skillInvocationLabel(`$${selected.id}`)}</code>
              <CopyButton
                text={`$${selected.id}`}
                idleLabel="复制引用"
                onCopyError={() => toast.error("无法复制技能引用")}
              />
            </div>
          </div>
        </SettingsEditor>
      )}
    </>
  );
}
