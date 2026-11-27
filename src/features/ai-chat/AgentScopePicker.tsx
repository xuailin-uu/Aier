import { Command } from "cmdk";
import { Check, ChevronDown, Folder } from "lucide-react";
import { useEffect, useId, useState } from "react";

import {
  ModelSelectorEmpty,
  ModelSelectorInput,
  ModelSelectorItem,
  ModelSelectorList,
} from "../../components/ai-elements";
import { Popover, PopoverContent, PopoverTrigger } from "../../components/ui";
import type { AiChatGroup } from "../../lib/ipc/bindings";

type ScopeOption = {
  value: string;
  label: string;
  directory?: string | null;
  project?: boolean;
};

export function AgentScopePicker({
  groups,
  groupId,
  additionalDirectory,
  disabled,
  onSelect,
}: {
  groups: AiChatGroup[];
  groupId: string | null;
  additionalDirectory: string | null;
  disabled: boolean;
  onSelect: (value: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const selectedLabelId = useId();
  useEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);

  const value = additionalDirectory ? "current-directory" : groupId ?? "machine";
  const options: ScopeOption[] = [
    { value: "machine", label: "本机" },
    ...groups.map((group) => ({
      value: group.id, label: group.name, directory: group.projectDirectory, project: true,
    })),
  ];
  if (additionalDirectory) {
    const name = additionalDirectory.split(/[\\/]/).filter(Boolean).at(-1) ?? additionalDirectory;
    const project = groups.find((group) => group.id === groupId);
    options.push({
      value: "current-directory",
      label: project ? `${project.name} · ${name}` : name,
      directory: additionalDirectory,
    });
  }
  options.push({ value: "pick", label: additionalDirectory ? "更换操作目录…" : "选择其他操作目录…" });
  if (additionalDirectory) options.push({ value: "clear-directory", label: "移除操作目录" });

  const selected = options.find((option) => option.value === value);
  return (
    <Popover open={open && !disabled} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          aria-describedby={selectedLabelId}
          aria-label="Agent 工作范围"
          className="ai-chat-agent-dock__scope"
          disabled={disabled}
          type="button"
        >
          <span id={selectedLabelId}>{selected?.label ?? "工作范围"}</span>
          <ChevronDown aria-hidden="true" size={16} />
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" aria-label="选择 Agent 工作范围" className="ai-chat-scope-picker" side="top">
        <Command
          defaultValue={selected?.value ?? "machine"}
          label="搜索项目"
          filter={(_value, search, keywords) =>
            keywords?.[0]?.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()) ? 1 : 0
          }
        >
          <ModelSelectorInput placeholder="搜索项目" />
          <ModelSelectorList className="ai-chat-scope-picker__list">
            <ModelSelectorEmpty>没有匹配的项目</ModelSelectorEmpty>
            {options.map((option) => (
              <ModelSelectorItem
                key={option.value}
                keywords={[option.label]}
                onSelect={() => {
                  setOpen(false);
                  if (option.value !== value) onSelect(option.value);
                }}
                title={option.directory ?? option.label}
                value={option.value}
              >
                {option.project && <Folder className="ai-chat-project-icon" aria-hidden="true" size={16} />}
                <span>{option.label}</span>
                {value === option.value && <Check role="img" aria-label="当前工作范围" size={14} />}
              </ModelSelectorItem>
            ))}
          </ModelSelectorList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
