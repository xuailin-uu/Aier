import { Command } from "cmdk";
import { BookOpenText, ClipboardList, FileArchive, Globe2, ImagePlus, Languages, Plug, ShieldCheck } from "lucide-react";
import { useMemo, type ReactNode, type RefObject } from "react";

import { Popover, PopoverAnchor, PopoverContent } from "../../components/ui";
import { skillDisplayName, skillSourceLabel, stripUserSkillPrefix } from "../../lib/agent/skill-display";
import type { InstalledSkill } from "../../lib/ipc/bindings";
import type { ComposerCommand, ComposerCommandId } from "./composer-commands";

type ComposerCommandMenuProps = {
  commands: readonly ComposerCommand[];
  content?: ReactNode;
  listId?: string;
  matchComposerWidth?: boolean;
  composerAnchorRef?: RefObject<HTMLFormElement | null>;
  anchorToComposer?: boolean;
  open: boolean;
  selectedId: ComposerCommandId | null;
  skillPicker?: {
    items: readonly InstalledSkill[];
    selectedId: string | null;
    status: string;
    onHighlight: (id: string) => void;
    onSelect: (id: string) => void;
  } | undefined;
  children: ReactNode;
  onOpenChange: (open: boolean) => void;
  onSelectedIdChange: (id: ComposerCommandId) => void;
  onSelect: (command: ComposerCommand) => void;
};

export function ComposerCommandIcon({ id }: { id: ComposerCommandId }) {
  switch (id) {
    case "mcp":
      return <Plug aria-hidden="true" size={18} />;
    case "contextCompression":
      return <FileArchive aria-hidden="true" size={18} />;
    case "webSearch":
      return <Globe2 aria-hidden="true" size={18} />;
    case "imageGeneration":
      return <ImagePlus aria-hidden="true" size={18} />;
    case "promptLibrary":
      return <BookOpenText aria-hidden="true" size={18} />;
    case "securityReview":
      return <ShieldCheck aria-hidden="true" size={18} />;
    case "planMode":
      return <ClipboardList aria-hidden="true" size={18} />;
    case "translation":
      return <Languages aria-hidden="true" size={18} />;
  }
}

export function ComposerCommandMenu({
  children,
  commands,
  content,
  listId = "ai-chat-command-menu-list",
  matchComposerWidth = false,
  composerAnchorRef,
  anchorToComposer = false,
  onOpenChange,
  onSelect,
  onSelectedIdChange,
  open,
  selectedId,
  skillPicker,
}: ComposerCommandMenuProps) {
  // Keep the textarea mounted when switching between command, prompt and MCP menus.
  const anchorRef = useMemo(() => ({
    get current() {
      const composer = composerAnchorRef?.current;
      return anchorToComposer ? composer ?? null
        : composer?.querySelector<HTMLDivElement>(".ai-chat-composer__input") ?? null;
    },
  }), [composerAnchorRef, anchorToComposer]);
  return (
    <Popover onOpenChange={onOpenChange} open={open}>
      {composerAnchorRef ? (
        <><PopoverAnchor virtualRef={anchorRef} />{children}</>
      ) : <PopoverAnchor asChild>{children}</PopoverAnchor>}
      <PopoverContent
        align="start"
        className={`ai-chat-command-menu${
          anchorToComposer ? " ai-chat-command-menu--composer-anchor"
            : matchComposerWidth ? " ai-chat-command-menu--composer-width" : ""
        }`}
        onOpenAutoFocus={content ? undefined : (event) => event.preventDefault()}
        onEscapeKeyDown={() => {
          if (anchorToComposer) {
            composerAnchorRef?.current?.querySelector("textarea")?.focus();
          }
        }}
        side="top"
        sideOffset={anchorToComposer ? 1 : 8}
      >
        {content ?? (
          <Command
            className="ai-chat-command-menu__command"
            label={skillPicker ? "选择已安装的 Skill" : "输入命令"}
            onValueChange={(value) => {
              if (skillPicker) {
                if (value) skillPicker.onHighlight(value);
              } else {
                const command = commands.find((item) => item.id === value);
                if (command) onSelectedIdChange(command.id);
              }
            }}
            shouldFilter={false}
            value={(skillPicker ? skillPicker.selectedId : selectedId) ?? ""}
          >
            <Command.List className="ai-chat-command-menu__list" id={listId}>
              {skillPicker ? (
                skillPicker.items.length === 0 ? (
                  <Command.Empty className="ai-chat-command-menu__empty">{skillPicker.status}</Command.Empty>
                ) : skillPicker.items.map((skill) => (
                  <Command.Item
                    className="ai-chat-command-menu__item"
                    key={skill.id}
                    onSelect={() => skillPicker.onSelect(skill.id)}
                    value={skill.id}
                  >
                    <span className="ai-chat-command-menu__icon"><BookOpenText size={18} aria-hidden="true" /></span>
                    <span className="ai-chat-command-menu__name" title={skillDisplayName(skill.name)}>
                      {skillDisplayName(skill.name)}
                    </span>
                    <span className="ai-chat-command-menu__description">
                      {skillSourceLabel(skill.id)} · {stripUserSkillPrefix(skill.description)}
                    </span>
                  </Command.Item>
                ))
              ) : commands.length === 0 ? (
                <Command.Empty className="ai-chat-command-menu__empty">
                  没有匹配命令
                </Command.Empty>
              ) : (
                commands.map((command) => (
                  <Command.Item
                    className="ai-chat-command-menu__item"
                    key={command.id}
                    onSelect={() => onSelect(command)}
                    value={command.id}
                  >
                    <span className="ai-chat-command-menu__icon">
                      <ComposerCommandIcon id={command.id} />
                    </span>
                    <span className="ai-chat-command-menu__name">{command.label}</span>
                    <span className="ai-chat-command-menu__description">
                      {command.description}
                    </span>
                  </Command.Item>
                ))
              )}
            </Command.List>
          </Command>
        )}
      </PopoverContent>
    </Popover>
  );
}
