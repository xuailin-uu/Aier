import { Ellipsis, Settings2, Star, X, type LucideIcon } from "lucide-react";
import { Dialog } from "radix-ui";
import { createContext, useContext, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from "./ContextMenu";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "./DropdownMenu";
import { ElementButton } from "./Element";

export const SettingsFooterTarget = createContext<HTMLElement | null>(null);

export function SettingsFooter({ children }: { children: ReactNode }) {
  const target = useContext(SettingsFooterTarget);
  return target ? createPortal(children, target) : children;
}

export function SettingsGroup({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="settings-group">
      <h3>{title}</h3>
      {children}
    </section>
  );
}

export function SettingsRow({
  title,
  description,
  children,
}: {
  title: string;
  description?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="settings-row">
      <div>
        <strong>{title}</strong>
        {description && <p>{description}</p>}
      </div>
      <div className="settings-row__control">{children}</div>
    </div>
  );
}

export function SettingsNumberRow({
  title,
  description,
  value,
  min,
  max,
  disabled,
  onCommit,
}: {
  title: string;
  description: string;
  value: number;
  min: number;
  max: number;
  disabled: boolean;
  onCommit: (next: string) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  return (
    <SettingsRow title={title} description={description}>
      <input
        className="settings-field-control"
        type="number"
        inputMode="numeric"
        aria-label={title}
        min={min}
        max={max}
        disabled={disabled}
        value={draft ?? value}
        onChange={(event) => setDraft(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") event.currentTarget.blur();
          if (event.key === "Escape") setDraft(null);
        }}
        onBlur={() => {
          if (draft !== null && draft !== String(value)) onCommit(draft);
          setDraft(null);
        }}
      />
    </SettingsRow>
  );
}

type Action = {
  label: string;
  icon: LucideIcon;
  run: () => void;
  disabled?: boolean | undefined;
  destructive?: boolean;
};

type EntryProps = {
  name: string;
  detail: ReactNode;
  icon: ReactNode;
  onEdit: () => void;
  actions?: Action[];
  disabled?: boolean;
  isDefault?: boolean;
  children?: ReactNode;
  editLabel?: string;
  handle?: ReactNode;
};

export function SettingsEntry({
  name,
  detail,
  icon,
  onEdit,
  disabled = false,
  actions = [],
  isDefault,
  children,
  editLabel = "配置",
  handle,
}: EntryProps) {
  const editAction = { label: editLabel, icon: Settings2, run: onEdit };
  const menu = (Item: typeof DropdownMenuItem | typeof ContextMenuItem, entries = actions) =>
    entries.map((action) => (
      <Item
        key={action.label}
        disabled={disabled || !!action.disabled}
        variant={action.destructive ? "destructive" : "default"}
        onSelect={action.run}
      >
        <action.icon size={15} aria-hidden="true" />
        {action.label}
      </Item>
    ));
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div className="settings-entry">
          {handle}
          <button
            className="settings-entry__label"
            type="button"
            onClick={onEdit}
            disabled={disabled}
            aria-label={editLabel + " " + name}
          >
            <span className="settings-entry__icon" aria-hidden="true">
              {icon}
            </span>
            <span className="settings-entry__copy">
              <span className="settings-entry__title">
                <strong title={name}>{name}</strong>
                {isDefault && (
                  <span className="settings-entry__default">
                    <Star size={13} />
                    默认
                  </span>
                )}
              </span>
              <span>{detail}</span>
            </span>
          </button>
          {children}
          <ElementButton disabled={disabled} className="settings-entry__edit" onClick={onEdit}>
            {editLabel}
          </ElementButton>
          {actions.length > 0 && (
            <DropdownMenu modal={false}>
              <DropdownMenuTrigger
                className="settings-icon"
                aria-label={name + " 更多操作"}
                disabled={disabled}
              >
                <Ellipsis size={18} />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">{menu(DropdownMenuItem)}</DropdownMenuContent>
            </DropdownMenu>
          )}
        </div>
      </ContextMenuTrigger>
      <ContextMenuContent>{menu(ContextMenuItem, [editAction, ...actions])}</ContextMenuContent>
    </ContextMenu>
  );
}

// The owning settings page retains the draft on failure and decides when to close.
export function SettingsEditor({
  title,
  icon,
  description,
  children,
  footer,
  busy,
  onClose,
  className = "",
}: {
  title: string;
  icon?: ReactNode;
  description?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  busy: boolean;
  onClose: () => void;
  className?: string;
}) {
  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content
          className={"dialog-content settings-editor " + className}
          onPointerDownOutside={(event) => event.preventDefault()}
        >
          <header>
            <Dialog.Title className="settings-editor__title">{icon}{title}</Dialog.Title>
            <Dialog.Close disabled={busy} aria-label="关闭" className="settings-icon">
              <X size={18} />
            </Dialog.Close>
          </header>
          <Dialog.Description className={description ? "" : "sr-only"}>
            {description || "编辑配置后保存，关闭将放弃本次修改。"}
          </Dialog.Description>
          <div className="settings-editor__scroll">
            <fieldset className="settings-editor__body" disabled={busy}>
              {children}
            </fieldset>
          </div>
          {footer && <footer className="settings-editor__footer">{footer}</footer>}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
