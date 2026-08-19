import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { AlertTriangle, ClipboardPaste, Command, Search, X } from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";

import type {
  RecentTerminalCommand,
  ShellKind,
  ShellProfile,
} from "../../lib/ipc/bindings";
import { decidePaste, type PasteDecision } from "./paste-policy";
import { shellLabel } from "./workspace-model";

type NewSessionDialogProps = {
  open: boolean;
  profiles: ShellProfile[];
  title?: string;
  onOpenChange: (open: boolean) => void;
  onChoose: (kind: ShellKind) => void;
};

export function NewSessionDialog({
  open,
  profiles,
  title = "新建终端标签",
  onOpenChange,
  onChoose,
}: NewSessionDialogProps) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>{title}</Dialog.Title>
              <Dialog.Description>Shell 只能从本机探测到的安全 Profile 中选择。</Dialog.Description>
            </div>
            <Dialog.Close className="icon-button" aria-label="关闭">
              <X size={16} />
            </Dialog.Close>
          </div>
          <div className="profile-list">
            {profiles.map((profile) => (
              <button
                className="profile-option"
                type="button"
                disabled={!profile.available}
                key={profile.id}
                onClick={() => onChoose(profile.kind)}
              >
                <Command size={17} aria-hidden="true" />
                <span>
                  <strong>{profile.displayName}</strong>
                  <small>
                    {profile.available
                      ? profile.capabilities.commandBlocks
                        ? "命令块与目录同步"
                        : "基础交互模式"
                      : "当前不可用"}
                  </small>
                </span>
              </button>
            ))}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

type PastePreviewDialogProps = {
  open: boolean;
  value: string;
  shellKind: ShellKind;
  capabilities: ShellProfile["capabilities"];
  onOpenChange: (open: boolean) => void;
  onConfirm: (decision: PasteDecision) => void;
};

export function PastePreviewDialog({
  open,
  value,
  shellKind,
  capabilities,
  onOpenChange,
  onConfirm,
}: PastePreviewDialogProps) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const decision = decidePaste(draft, shellKind, capabilities);
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content paste-dialog">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>多行粘贴预览</Dialog.Title>
              <Dialog.Description>
                {shellLabel(shellKind)} · {draft.split("\n").length} 行
              </Dialog.Description>
            </div>
            <Dialog.Close className="icon-button" aria-label="关闭">
              <X size={16} />
            </Dialog.Close>
          </div>
          {decision.warning && (
            <div className="inline-warning" role="status">
              <AlertTriangle size={16} aria-hidden="true" />
              {decision.warning}
            </div>
          )}
          <textarea
            autoFocus
            className="paste-editor"
            spellCheck={false}
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
          />
          <div className="dialog-actions">
            <Dialog.Close className="button button--secondary">取消</Dialog.Close>
            <button
              className={decision.requiresExecution ? "button button--warning" : "button button--primary"}
              type="button"
              onClick={() => onConfirm(decision)}
            >
              <ClipboardPaste size={15} />
              {decision.requiresExecution ? "粘贴并执行" : "插入到终端"}
            </button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

type TextPromptDialogProps = {
  open: boolean;
  title: string;
  label: string;
  initialValue?: string;
  onOpenChange: (open: boolean) => void;
  onSubmit: (value: string) => void;
};

export function TextPromptDialog({
  open,
  title,
  label,
  initialValue = "",
  onOpenChange,
  onSubmit,
}: TextPromptDialogProps) {
  const [value, setValue] = useState(initialValue);
  useEffect(() => setValue(initialValue), [initialValue, open]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!value.trim()) return;
    onSubmit(value);
  };
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small">
          <form onSubmit={submit}>
            <Dialog.Title>{title}</Dialog.Title>
            <label className="field-label">
              {label}
              <input autoFocus value={value} onChange={(event) => setValue(event.target.value)} />
            </label>
            <div className="dialog-actions">
              <Dialog.Close className="button button--secondary">取消</Dialog.Close>
              <button className="button button--primary" type="submit">确认</button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

type ConfirmDialogProps = {
  open: boolean;
  title: string;
  description: string;
  confirmLabel?: string;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => void;
};

export function ConfirmDialog({
  open,
  title,
  description,
  confirmLabel = "删除",
  onOpenChange,
  onConfirm,
}: ConfirmDialogProps) {
  return (
    <AlertDialog.Root open={open} onOpenChange={onOpenChange}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="dialog-overlay" />
        <AlertDialog.Content className="dialog-content dialog-content--small">
          <AlertDialog.Title>{title}</AlertDialog.Title>
          <AlertDialog.Description>{description}</AlertDialog.Description>
          <div className="dialog-actions">
            <AlertDialog.Cancel className="button button--secondary">取消</AlertDialog.Cancel>
            <AlertDialog.Action className="button button--destructive" onClick={onConfirm}>
              {confirmLabel}
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

type RecentCommandsDialogProps = {
  open: boolean;
  commands: RecentTerminalCommand[];
  onOpenChange: (open: boolean) => void;
  onInsert: (command: string) => void;
};

export function RecentCommandsDialog({
  open,
  commands,
  onOpenChange,
  onInsert,
}: RecentCommandsDialogProps) {
  const [search, setSearch] = useState("");
  const visible = commands.filter((item) =>
    item.command.toLocaleLowerCase().includes(search.toLocaleLowerCase()),
  );
  const groups = [
    {
      id: "powershell",
      label: "PowerShell",
      items: visible.filter((item) => item.shellKind !== "cmd"),
    },
    {
      id: "cmd",
      label: "CMD",
      items: visible.filter((item) => item.shellKind === "cmd"),
    },
  ].filter((group) => group.items.length > 0);
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content command-history-dialog">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>最近命令</Dialog.Title>
              <Dialog.Description>全应用最近 20 条不同命令；选择后只插入，不执行。</Dialog.Description>
            </div>
            <Dialog.Close className="icon-button" aria-label="关闭"><X size={16} /></Dialog.Close>
          </div>
          <label className="search-field">
            <Search size={15} aria-hidden="true" />
            <input value={search} placeholder="筛选命令" onChange={(event) => setSearch(event.target.value)} />
          </label>
          <div className="recent-command-list">
            {groups.map((group) => (
              <section className="recent-command-group" key={group.id}>
                <h3>{group.label}</h3>
                {group.items.map((item) => (
                  <button key={item.id} type="button" onClick={() => onInsert(item.command)}>
                    <code>{item.command}</code>
                    <small>{shellLabel(item.shellKind)}</small>
                  </button>
                ))}
              </section>
            ))}
            {visible.length === 0 && <div className="empty-compact">暂无匹配命令</div>}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

export function SideDrawer({
  open,
  title,
  onOpenChange,
  children,
}: {
  open: boolean;
  title: string;
  onOpenChange: (open: boolean) => void;
  children: ReactNode;
}) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="side-drawer">
          <div className="dialog-heading">
            <Dialog.Title>{title}</Dialog.Title>
            <Dialog.Close className="icon-button" aria-label="关闭"><X size={16} /></Dialog.Close>
          </div>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
