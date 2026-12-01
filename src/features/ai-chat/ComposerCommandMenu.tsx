import { Command } from "cmdk";
import { BookOpenText, ClipboardList, FileArchive, Globe2, ImagePlus, Languages, Plug, ShieldCheck } from "lucide-react";
import { useMemo, type ReactNode, type RefObject } from "react";

import { Popover, PopoverAnchor, PopoverContent } from "../../components/ui";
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
        onInteractOutside={(event) => {
          const target = event.target;
          // Let the toolbar button toggle its own panel without an outside-click race.
          if (anchorToComposer && target instanceof Element
            && composerAnchorRef?.current?.contains(target)
            && target.closest(".ai-chat-mcp-selection")) event.preventDefault();
        }}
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
