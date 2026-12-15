import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { BookOpenText, LoaderCircle, RefreshCw, Search } from "lucide-react";
import { toast } from "sonner";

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
import { commands, type InstalledSkill } from "../../lib/ipc/bindings";
import { AiSettingsPagination } from "./AiSettingsPagination";
import { pageItems } from "./ai-settings-pagination";
import { commandData, errorMessage } from "./ipc";

function sourceName(skill: InstalledSkill) {
  if (skill.id.startsWith("project/")) return "项目";
  if (skill.id.startsWith("user/")) return "用户";
  return "自定义目录";
}

export function InstalledSkillsPanel() {
  const [groupId, setGroupId] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [page, setPage] = useState(1);
  const [selected, setSelected] = useState<InstalledSkill | null>(null);
  const groups = useQuery({
    queryKey: ["ai", "settings-skills", "projects"],
    queryFn: () => commandData(commands.listAiChatGroups()),
    select: (items) => items.filter((group) => group.projectDirectory),
    retry: false,
  });
  const skills = useQuery({
    queryKey: ["ai", "settings-skills", "installed", groupId],
    queryFn: () => commandData(commands.listAiSettingsSkills(groupId)),
    retry: false,
    gcTime: 0,
  });
  const term = search.trim().toLowerCase();
  const filtered = (skills.data ?? []).filter((skill) =>
    [skill.id, skill.name, skill.description, sourceName(skill)].some((text) => text.toLowerCase().includes(term)),
  );
  const result = pageItems(filtered, page);
  const refreshing = skills.isFetching || groups.isFetching;
  return (
    <>
      <div className="settings-filters mcp-plugins__filters">
        <label className="search-field">
          <Search size={15} aria-hidden="true" />
          <input
            aria-label="搜索已安装的技能"
            placeholder="搜索技能名称、标识或描述"
            value={search}
            onChange={(event) => { setSearch(event.target.value); setPage(1); }}
          />
        </label>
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
          无法读取项目列表。{errorMessage(groups.error)}
        </p>
      )}
      {skills.isPending ? (
        <div className="settings-state" role="status">
          <LoaderCircle className="is-spinning" size={18} />正在读取已安装的技能…
        </div>
      ) : skills.error ? (
        <div className="settings-state" role="alert">
          <p>{errorMessage(skills.error)}</p>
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
              name={skill.name}
              detail={<span title={skill.description}>{skill.description || skill.id}</span>}
              editLabel="查看详情"
              onEdit={() => setSelected(skill)}
            >
              <span className="settings-entry__status">{sourceName(skill)}</span>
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
          title={selected.name}
          icon={<BookOpenText size={19} />}
          description={sourceName(selected) + " · 已安装的技能"}
          busy={false}
          onClose={() => setSelected(null)}
        >
          <div className="installed-skill-details">
            {selected.description && <p>{selected.description}</p>}
            <p>{selected.id.startsWith("project/")
              ? "在该项目的智能体对话中输入以下引用即可使用此技能。"
              : "在智能体对话中输入以下引用即可使用此技能。"}</p>
            <div>
              <code>{`$${selected.id}`}</code>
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
