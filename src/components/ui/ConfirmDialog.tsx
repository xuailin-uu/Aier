import type { ReactNode } from "react";
import { AlertDialog } from "radix-ui";

type ConfirmDialogProps = {
  open: boolean;
  title: ReactNode;
  description: ReactNode;
  contentClassName?: string;
  overlayClassName?: string;
  confirmLabel?: string;
  confirmVariant?: "primary" | "destructive";
  pending?: boolean;
  pendingLabel?: string;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => void | Promise<void>;
};

export function ConfirmDialog({
  open,
  title,
  description,
  contentClassName,
  overlayClassName,
  confirmLabel = "删除",
  confirmVariant = "destructive",
  pending = false,
  pendingLabel = "处理中…",
  onOpenChange,
  onConfirm,
}: ConfirmDialogProps) {
  return (
    <AlertDialog.Root
      open={open}
      onOpenChange={(nextOpen) => {
        if (!pending) onOpenChange(nextOpen);
      }}
    >
      <AlertDialog.Portal>
        <AlertDialog.Overlay className={`dialog-overlay${overlayClassName ? ` ${overlayClassName}` : ""}`} />
        <AlertDialog.Content
          className={`dialog-content dialog-content--small${contentClassName ? ` ${contentClassName}` : ""}`}
        >
          <AlertDialog.Title>{title}</AlertDialog.Title>
          <AlertDialog.Description>{description}</AlertDialog.Description>
          <div className="dialog-actions">
            <AlertDialog.Cancel className="button button--secondary" disabled={pending}>
              取消
            </AlertDialog.Cancel>
            <AlertDialog.Action
              className={`button button--${confirmVariant}`}
              disabled={pending}
              onClick={(event) => {
                const result = onConfirm();
                if (result instanceof Promise) event.preventDefault();
              }}
            >
              {pending ? pendingLabel : confirmLabel}
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
