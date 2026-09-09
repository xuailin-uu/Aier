import { Command } from "cmdk";
import { BookOpenText, FileArchive, Globe2, ImagePlus, Languages, Plug } from "lucide-react";
import type { ReactNode } from "react";

import { Popover, PopoverAnchor, PopoverContent } from "../../components/ui";
import type { ComposerCommand, ComposerCommandId } from "./composer-commands";

type ComposerCommandMenuProps = {
  commands: readonly ComposerCommand[];
  content?: ReactNode;
  listId?: string;
  matchComposerWidth?: boolean;
  open: boolean;
  selectedId: ComposerCommandId | null;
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
  onOpenChange,
  onSelect,
  onSelectedIdChange,
  open,
  selectedId,
}: ComposerCommandMenuProps) {
  return (
    <Popover onOpenChange={onOpenChange} open={open}>
      <PopoverAnchor asChild>{children}</PopoverAnchor>
      <PopoverContent
        align="start"
        className={`ai-chat-command-menu${
          matchComposerWidth ? " ai-chat-command-menu--composer-width" : ""
        }`}
        onOpenAutoFocus={content ? undefined : (event) => event.preventDefault()}
        side="top"
        sideOffset={8}
      >
        {content ?? (
          <Command
            className="ai-chat-command-menu__command"
            label="输入命令"
            onValueChange={(value) => {
              const command = commands.find((item) => item.id === value);
              if (command) onSelectedIdChange(command.id);
            }}
            shouldFilter={false}
            value={selectedId ?? ""}
          >
            <Command.List className="ai-chat-command-menu__list" id={listId}>
              {commands.length === 0 ? (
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
