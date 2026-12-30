import { SecretField } from "./SecretField";
import { DialogCloseButton } from "./DialogCloseButton";
import { useEffect, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { Dialog } from "radix-ui";


type TextEntryDialogProps = {
  open: boolean;
  title: string;
  label: string;
  confirmLabel?: string;
  pending?: boolean;
  onDirtyChange?: (dirty: boolean) => void;
  onOpenChange: (open: boolean) => void;
  onConfirm: (value: string) => void;
} & (
  | { password: true; initialValue?: never; maxLength?: never }
  | { password?: false; initialValue?: string; maxLength?: number }
);

export function TextEntryDialog({ open, title, label, password = false, initialValue = "", confirmLabel = "确认", maxLength, pending = false, onDirtyChange, onOpenChange, onConfirm }: TextEntryDialogProps) {
  const [value, setValue] = useState(initialValue);
  const [hasPassword, setHasPassword] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    setValue(initialValue);
    setHasPassword(false);
  }, [initialValue, open]);
  const dirty = open && (password ? hasPassword : value !== initialValue);
  const canSubmit = password ? hasPassword : Boolean(value.trim());
  useLayoutEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);
  useLayoutEffect(() => {
    if (password && !pending && input.current?.value) {
      input.current.focus();
      input.current.select();
    }
  }, [password, pending]);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const normalized = password ? input.current?.value : value.trim();
    if (normalized && !pending) onConfirm(normalized);
  };

  return <Dialog.Root open={open} onOpenChange={next => { if (!pending) onOpenChange(next); }}>
    <Dialog.Portal><Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content dialog-content--small workspace-dialog text-entry-dialog" onOpenAutoFocus={event => { event.preventDefault(); input.current?.focus(); input.current?.select(); }}>
        <form onSubmit={submit}>
          <div className="dialog-heading"><Dialog.Title>{title}</Dialog.Title><DialogCloseButton aria-label="关闭" disabled={pending} /></div>
          {password ? (
            <div className="field-label">{label}
              <SecretField password ref={input} label={label} readOnly={pending}
                onChange={event => setHasPassword(Boolean(event.target.value))} />
            </div>
          ) : (
            <label className="field-label">{label}<input ref={input} value={value} maxLength={maxLength} onChange={event => setValue(event.target.value)} /></label>
          )}
          <div className="dialog-actions"><Dialog.Close className="button button--secondary" disabled={pending}>取消</Dialog.Close><button className="button button--primary" type="submit" disabled={pending || !canSubmit}>{pending ? "处理中…" : confirmLabel}</button></div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
