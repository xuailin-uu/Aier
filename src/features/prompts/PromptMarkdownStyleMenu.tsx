import { useMemo } from "react";

import { Popover, PopoverAnchor, PopoverContent } from "../../components/ui";
import {
  promptBackgroundColors,
  promptTextColors,
  type PromptBackgroundColor,
  type PromptTextColor,
} from "../../components/markdown/promptMarkdownStyle";
import type { PromptStyleSelection } from "./PromptMarkdownStyleExtension";

type PromptMarkdownStyleMenuProps = {
  anchor: HTMLElement | null;
  onBackgroundColorChange: (color: PromptBackgroundColor | null) => void;
  onOpenChange: (open: boolean) => void;
  onReset: () => void;
  onTextColorChange: (color: PromptTextColor | null) => void;
  open: boolean;
  selection: PromptStyleSelection;
};

export function PromptMarkdownStyleMenu({
  anchor,
  onBackgroundColorChange,
  onOpenChange,
  onReset,
  onTextColorChange,
  open,
  selection,
}: PromptMarkdownStyleMenuProps) {
  const virtualRef = useMemo(() => ({ current: anchor }), [anchor]);

  return (
    <Popover open={open && anchor !== null} onOpenChange={onOpenChange}>
      <PopoverAnchor virtualRef={virtualRef} />
      <PopoverContent
        align="start"
        aria-label="字体颜色与背景颜色"
        className="prompt-markdown-style-menu"
        collisionPadding={8}
        onCloseAutoFocus={(event) => event.preventDefault()}
        onOpenAutoFocus={(event) => event.preventDefault()}
        side="bottom"
        sideOffset={6}
      >
        <fieldset className="prompt-markdown-style-menu__section">
          <legend>字体颜色</legend>
          <div className="prompt-markdown-style-menu__text-colors">
            {promptTextColors.map((option) => (
              <button
                key={option.key ?? "default"}
                type="button"
                className="prompt-markdown-style-menu__text-color"
                data-color={option.key ?? "default"}
                aria-label={option.label}
                aria-pressed={selection.color === option.key}
                title={option.label}
                onClick={() => onTextColorChange(option.key)}
                onPointerDown={(event) => event.preventDefault()}
              >
                A
              </button>
            ))}
          </div>
        </fieldset>

        <fieldset className="prompt-markdown-style-menu__section">
          <legend>背景颜色</legend>
          <div className="prompt-markdown-style-menu__background-colors">
            {promptBackgroundColors.map((option) => (
              <button
                key={option.key ?? "default"}
                type="button"
                className="prompt-markdown-style-menu__background-color"
                data-color={option.key ?? "default"}
                aria-label={option.label}
                aria-pressed={selection.backgroundColor === option.key}
                title={option.label}
                onClick={() => onBackgroundColorChange(option.key)}
                onPointerDown={(event) => event.preventDefault()}
              />
            ))}
          </div>
        </fieldset>

        <button
          type="button"
          className="prompt-markdown-style-menu__reset"
          onClick={onReset}
          onPointerDown={(event) => event.preventDefault()}
        >
          恢复默认
        </button>
      </PopoverContent>
    </Popover>
  );
}
