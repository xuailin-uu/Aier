import { ConfirmDialog } from "../../components/ui";
export { TextEntryDialog } from "../../components/ui/TextEntryDialog";

type DeleteEntryDialogProps = {
  open: boolean;
  entryName: string;
  entryPath: string;
  permanent: boolean;
  onOpenChange: (open: boolean) => void;
  pending?: boolean;
  onConfirm: () => void | Promise<void>;
};

export function DeleteEntryDialog({
  open,
  entryName,
  entryPath,
  permanent,
  onOpenChange,
  onConfirm,
  pending = false,
}: DeleteEntryDialogProps) {
  const action = permanent ? "永久删除" : "移到回收站";
  return (
    <ConfirmDialog
      open={open}
      title={action}
      description={
        permanent
          ? "确定永久删除“" + entryPath + "”吗？此操作将跳过回收站，无法撤销。"
          : "确定要将“" + entryName + "”移到回收站吗？"
      }
      contentClassName="workspace-dialog fm-delete-dialog"
      confirmLabel={action}
      pending={pending}
      onOpenChange={onOpenChange}
      onConfirm={onConfirm}
    />
  );
}
