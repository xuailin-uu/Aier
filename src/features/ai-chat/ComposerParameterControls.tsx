import { ChevronDown, SlidersHorizontal } from "lucide-react";
import { Fragment } from "react";

import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "../../components/ui";
import {
  extraBodyControlSummary,
  type ExtraBodyControl,
} from "./extra-body-controls";

type ComposerParameterControlsProps = {
  controls: readonly ExtraBodyControl[];
  onChange: (controlId: string, selectedItemIds: string[]) => void;
  selectedItemIds: (control: ExtraBodyControl) => readonly string[];
};

type ParameterControlOptionsProps = {
  control: ExtraBodyControl;
  keepOpen?: boolean;
  onChange: (selectedItemIds: string[]) => void;
  selectedItemIds: readonly string[];
};

function ParameterControlOptions({
  control,
  keepOpen = false,
  onChange,
  selectedItemIds,
}: ParameterControlOptionsProps) {
  const selected = new Set(selectedItemIds);
  const keepOpenProps = keepOpen
    ? { onSelect: (event: Event) => event.preventDefault() }
    : {};

  return (
    <>
      <DropdownMenuLabel className="ai-chat-extra-body-menu__label">
        {control.label}
      </DropdownMenuLabel>
      {control.mode === "single" ? (
        <DropdownMenuRadioGroup
          value={selectedItemIds[0] ?? ""}
          onValueChange={(itemId) => onChange([itemId])}
        >
          {control.options.map((option) => (
            <DropdownMenuRadioItem
              className="ai-chat-extra-body-menu__item"
              key={option.id}
              value={option.id}
              {...keepOpenProps}
            >
              <span><strong>{option.label}</strong></span>
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      ) : control.options.map((option) => (
        <DropdownMenuCheckboxItem
          checked={selected.has(option.id)}
          className="ai-chat-extra-body-menu__item"
          key={option.id}
          onCheckedChange={(checked) => onChange(checked
            ? [...selectedItemIds, option.id]
            : selectedItemIds.filter((itemId) => itemId !== option.id))}
          onSelect={(event) => event.preventDefault()}
        >
          <span><strong>{option.label}</strong></span>
        </DropdownMenuCheckboxItem>
      ))}
    </>
  );
}

function ParameterControlMenu({
  control,
  onChange,
  selectedItemIds,
}: Omit<ParameterControlOptionsProps, "keepOpen">) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button className="ai-chat-extra-body-control" type="button" title={control.label}>
          <span>{control.label}</span>
          <small>{extraBodyControlSummary(control, selectedItemIds)}</small>
          <ChevronDown size={13} aria-hidden="true" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="start"
        className="ai-chat-extra-body-menu"
        collisionPadding={8}
        sideOffset={6}
      >
        <ParameterControlOptions
          control={control}
          onChange={onChange}
          selectedItemIds={selectedItemIds}
        />
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function ComposerParameterControls({
  controls,
  onChange,
  selectedItemIds,
}: ComposerParameterControlsProps) {
  if (controls.length === 0) return null;
  const canCollapse = controls.length > 1;

  return (
    <div
      className="ai-chat-parameter-controls"
      data-can-collapse={canCollapse ? "true" : "false"}
    >
      <div className="ai-chat-parameter-controls__expanded">
        {controls.map((control) => {
          const selected = selectedItemIds(control);
          return (
            <ParameterControlMenu
              control={control}
              key={control.controlId}
              onChange={(items) => onChange(control.controlId, items)}
              selectedItemIds={selected}
            />
          );
        })}
      </div>
      {canCollapse && (
        <div className="ai-chat-parameter-controls__compact">
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                aria-label={`设置模型参数，共 ${controls.length} 项`}
                className="ai-chat-extra-body-control ai-chat-parameter-controls__trigger"
                title="设置模型参数"
                type="button"
              >
                <SlidersHorizontal size={14} aria-hidden="true" />
                <span>参数</span>
                <small>{controls.length}</small>
                <ChevronDown size={13} aria-hidden="true" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent
              align="start"
              className="ai-chat-extra-body-menu ai-chat-parameter-controls__menu"
              collisionPadding={8}
              sideOffset={6}
            >
              <DropdownMenuLabel className="ai-chat-parameter-controls__title">
                模型参数
              </DropdownMenuLabel>
              {controls.map((control, index) => (
                <Fragment key={control.controlId}>
                  {index > 0 && <DropdownMenuSeparator />}
                  <ParameterControlOptions
                    control={control}
                    keepOpen
                    onChange={(items) => onChange(control.controlId, items)}
                    selectedItemIds={selectedItemIds(control)}
                  />
                </Fragment>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      )}
    </div>
  );
}
