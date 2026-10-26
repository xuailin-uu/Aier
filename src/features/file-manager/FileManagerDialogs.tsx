import { AlertDialog } from "radix-ui";
export { TextEntryDialog } from "../../components/ui/TextEntryDialog";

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
