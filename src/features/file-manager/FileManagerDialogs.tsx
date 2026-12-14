import { ConfirmDialog } from "../../components/ui";
export { TextEntryDialog } from "../../components/ui/TextEntryDialog";

type DeleteEntryDialogProps = {
  open: boolean;
  entryName: string;
  count?: number;
  entryPath: string;
  permanent: boolean;
  onOpenChange: (open: boolean) => void;
  pending?: boolean;
  onConfirm: () => void | Promise<void>;
};

export function DeleteEntryDialog({
  open,
  entryName,
  count = 1,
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
          : count > 1
            ? "确定将所选的 " + count + " 个项目移到回收站吗？文件夹内的所有内容也会一并移动。"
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
