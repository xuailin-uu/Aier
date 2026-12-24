import { Command } from "cmdk";
import { Check, ChevronDown, Folder, FolderOpen, FolderMinus, Monitor, Server, type LucideIcon } from "lucide-react";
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
  icon: LucideIcon;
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

  const remoteProject = groups.find(group => group.id === groupId)?.remoteProjectDirectory;
  const localDirectory = remoteProject ? null : additionalDirectory;
  const value = localDirectory ? "current-directory" : groupId ?? "machine";
  const options: ScopeOption[] = [
    { value: "machine", label: "本机", icon: Monitor },
    ...groups.map((group) => ({
      value: group.id,
      label: group.name,
      directory: group.remoteProjectDirectory ?? group.projectDirectory,
      icon: group.remoteProjectDirectory ? Server : Folder,
    })),
  ];
  if (localDirectory) {
    const name = localDirectory.split(/[\\/]/).filter(Boolean).at(-1) ?? localDirectory;
    const project = groups.find((group) => group.id === groupId);
    options.push({
      value: "current-directory", icon: FolderOpen,
      label: project ? `${project.name} · ${name}` : name,
      directory: localDirectory,
    });
  }
  if (!remoteProject) options.push({ value: "pick", label: "自定义路径", icon: FolderOpen });
  if (localDirectory) options.push({ value: "clear-directory", label: "移除操作目录", icon: FolderMinus });

  const selected = options.find((option) => option.value === value);
  const selectedIcon = selected?.icon ?? Folder;
  const ScopeIcon = open && !disabled && selectedIcon === Folder ? FolderOpen : selectedIcon;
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
          <ScopeIcon aria-hidden="true" size={15} />
          <span id={selectedLabelId} title={selected?.directory ?? selected?.label}>{selected?.label ?? "工作范围"}</span>
          <ChevronDown aria-hidden="true" size={13} />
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
                <option.icon aria-hidden="true" size={15} />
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
