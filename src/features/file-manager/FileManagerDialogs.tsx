import { useEffect, useState, type FormEvent } from "react";
import { AlertDialog, Dialog } from "radix-ui";
import { X } from "lucide-react";

type TextEntryDialogProps = {
  open: boolean;
  title: string;
  label: string;
  initialValue?: string;
  confirmLabel?: string;
  onOpenChange: (open: boolean) => void;
  onConfirm: (value: string) => void;
};

export function TextEntryDialog({
  open,
  title,
  label,
  initialValue = "",
  confirmLabel = "确认",
  onOpenChange,
  onConfirm,
}: TextEntryDialogProps) {
  const [value, setValue] = useState(initialValue);
  useEffect(() => setValue(initialValue), [initialValue, open]);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const normalized = value.trim();
    if (!normalized) return;
    onConfirm(normalized);
  };

  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small file-manager-dialog workspace-dialog">
          <form onSubmit={submit}>
            <div className="dialog-heading">
              <Dialog.Title>{title}</Dialog.Title>
              <Dialog.Close className="icon-button" aria-label="关闭">
                <X size={16} />
              </Dialog.Close>
            </div>
            <label className="field-label">
              {label}
              <input autoFocus value={value} onChange={(event) => setValue(event.target.value)} />
            </label>
            <div className="dialog-actions">
              <Dialog.Close className="button button--secondary">取消</Dialog.Close>
              <button className="button button--primary" type="submit">
                {confirmLabel}
              </button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

type DeleteEntryDialogProps = {
  open: boolean;
  entryName: string;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => void;
};

export function DeleteEntryDialog({
  open,
  entryName,
  onOpenChange,
  onConfirm,
}: DeleteEntryDialogProps) {
  return (
    <AlertDialog.Root open={open} onOpenChange={onOpenChange}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="dialog-overlay" />
        <AlertDialog.Content className="dialog-content dialog-content--small workspace-dialog">
          <AlertDialog.Title>移到回收站</AlertDialog.Title>
          <AlertDialog.Description>
            确定要将“{entryName}”移到 Windows 回收站吗？
          </AlertDialog.Description>
          <div className="dialog-actions">
            <AlertDialog.Cancel className="button button--secondary">取消</AlertDialog.Cancel>
            <AlertDialog.Action className="button button--destructive" onClick={onConfirm}>
              移到回收站
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
