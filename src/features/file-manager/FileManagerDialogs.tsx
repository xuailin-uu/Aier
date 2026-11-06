import { ConfirmDialog } from "../../components/ui";
export { TextEntryDialog } from "../../components/ui/TextEntryDialog";

type DeleteEntryDialogProps = {
  open: boolean;
  entryName: string;
  onOpenChange: (open: boolean) => void;
  pending?: boolean;
  onConfirm: () => void | Promise<void>;
};

export function DeleteEntryDialog({
  open,
  entryName,
  onOpenChange,
  onConfirm,
  pending = false,
}: DeleteEntryDialogProps) {
  return (
    <ConfirmDialog open={open} title="移到回收站" description={`确定要将“${entryName}”移到 Windows 回收站吗？`} contentClassName="workspace-dialog" confirmLabel="移到回收站" pending={pending} onOpenChange={onOpenChange} onConfirm={onConfirm} />
  );
}
