import { DialogCloseButton } from "./DialogCloseButton";
import { useEffect, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { Dialog } from "radix-ui";


type TextEntryDialogProps = {
  open: boolean;
  title: string;
  label: string;
  initialValue?: string;
  confirmLabel?: string;
  maxLength?: number;
  pending?: boolean;
  onDirtyChange?: (dirty: boolean) => void;
  onOpenChange: (open: boolean) => void;
  onConfirm: (value: string) => void;
};

export function TextEntryDialog({ open, title, label, initialValue = "", confirmLabel = "确认", maxLength, pending = false, onDirtyChange, onOpenChange, onConfirm }: TextEntryDialogProps) {
  const [value, setValue] = useState(initialValue);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => setValue(initialValue), [initialValue, open]);
  const dirty = open && value !== initialValue;
  useLayoutEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const normalized = value.trim();
    if (normalized && !pending) onConfirm(normalized);
  };

  return <Dialog.Root open={open} onOpenChange={next => { if (!pending) onOpenChange(next); }}>
    <Dialog.Portal><Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content dialog-content--small workspace-dialog text-entry-dialog" onOpenAutoFocus={event => { event.preventDefault(); input.current?.focus(); input.current?.select(); }}>
        <form onSubmit={submit}>
          <div className="dialog-heading"><Dialog.Title>{title}</Dialog.Title><DialogCloseButton aria-label="关闭" disabled={pending} /></div>
          <label className="field-label">{label}<input ref={input} value={value} maxLength={maxLength} onChange={event => setValue(event.target.value)} /></label>
          <div className="dialog-actions"><Dialog.Close className="button button--secondary" disabled={pending}>取消</Dialog.Close><button className="button button--primary" type="submit" disabled={pending || !value.trim()}>{pending ? "处理中…" : confirmLabel}</button></div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
