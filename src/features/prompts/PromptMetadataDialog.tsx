import { useEffect, useState, type FormEvent } from "react";
import { Check, Plus, Trash2, X } from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";

import { showSaveSuccessToast } from "../../components/ui";

type MetadataItem = {
  id: string;
  name: string;
};

type PromptMetadataDialogProps = {
  counts: ReadonlyMap<string, number>;
  items: MetadataItem[];
  kind: "category" | "tag";
  onCreate: (name: string) => Promise<void>;
  onDelete: (id: string) => Promise<void>;
  onOpenChange: (open: boolean) => void;
  onUpdate: (id: string, name: string) => Promise<void>;
  open: boolean;
};

export function PromptMetadataDialog({
  counts,
  items,
  kind,
  onCreate,
  onDelete,
  onOpenChange,
  onUpdate,
  open,
}: PromptMetadataDialogProps) {
  const label = kind === "category" ? "分类" : "标签";
  const [newName, setNewName] = useState("");
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [busyId, setBusyId] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<MetadataItem | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setDrafts(Object.fromEntries(items.map((item) => [item.id, item.name])));
  }, [items]);

  useEffect(() => {
    if (!open) return;
    setNewName("");
    setError(null);
    setDeleteTarget(null);
  }, [open]);

  const create = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const name = newName.trim();
    if (!name) return;
    setBusyId("new");
    setError(null);
    try {
      await onCreate(name);
      setNewName("");
    } catch (createError) {
      setError(createError instanceof Error ? createError.message : `创建${label}失败`);
    } finally {
      setBusyId(null);
    }
  };

  const update = async (item: MetadataItem) => {
    const name = drafts[item.id]?.trim() ?? "";
    if (!name || name === item.name) return;
    setBusyId(item.id);
    setError(null);
    try {
      await onUpdate(item.id, name);
      showSaveSuccessToast(`${label}名称已保存。`);
    } catch (updateError) {
      setError(updateError instanceof Error ? updateError.message : `更新${label}失败`);
    } finally {
      setBusyId(null);
    }
  };

  const confirmDelete = async () => {
    if (!deleteTarget) return;
    setBusyId(deleteTarget.id);
    setError(null);
    try {
      await onDelete(deleteTarget.id);
      setDeleteTarget(null);
    } catch (deleteError) {
      setError(deleteError instanceof Error ? deleteError.message : `删除${label}失败`);
    } finally {
      setBusyId(null);
    }
  };

  return (
    <>
      <Dialog.Root open={open} onOpenChange={onOpenChange}>
        <Dialog.Portal>
          <Dialog.Overlay className="dialog-overlay" />
          <Dialog.Content className="dialog-content prompt-metadata-dialog workspace-dialog">
            <header className="dialog-header">
              <div>
                <Dialog.Title>管理{label}</Dialog.Title>
                <Dialog.Description>
                  就地新增、重命名或删除；变更会立即同步到提示词卡片。
                </Dialog.Description>
              </div>
              <Dialog.Close className="icon-button" aria-label="关闭">
                <X size={16} aria-hidden="true" />
              </Dialog.Close>
            </header>

            <form className="prompt-metadata-dialog__create" onSubmit={(event) => void create(event)}>
              <label className="sr-only" htmlFor={`new-prompt-${kind}`}>新建{label}</label>
              <input
                id={`new-prompt-${kind}`}
                maxLength={kind === "category" ? 40 : 32}
                placeholder={`输入${label}名称`}
                value={newName}
                onChange={(event) => setNewName(event.target.value)}
              />
              <button
                className="button button--primary"
                type="submit"
                disabled={!newName.trim() || busyId !== null}
              >
                <Plus size={15} aria-hidden="true" />
                新增
              </button>
            </form>

            <div className="prompt-metadata-list">
              {items.length > 0 ? items.map((item) => {
                const usageCount = counts.get(item.id) ?? 0;
                const draft = drafts[item.id] ?? item.name;
                return (
                  <div className="prompt-metadata-row" key={item.id}>
                    <input
                      aria-label={`${item.name}${label}名称`}
                      maxLength={kind === "category" ? 40 : 32}
                      value={draft}
                      onChange={(event) =>
                        setDrafts((current) => ({ ...current, [item.id]: event.target.value }))
                      }
                    />
                    <span>{usageCount} 条提示词</span>
                    <button
                      className="icon-button"
                      type="button"
                      aria-label={`保存${item.name}`}
                      title="保存名称"
                      disabled={!draft.trim() || draft.trim() === item.name || busyId !== null}
                      onClick={() => void update(item)}
                    >
                      <Check size={15} aria-hidden="true" />
                    </button>
                    <button
                      className="icon-button"
                      type="button"
                      aria-label={`删除${item.name}`}
                      title={`删除${label}`}
                      disabled={busyId !== null}
                      onClick={() => setDeleteTarget(item)}
                    >
                      <Trash2 size={15} aria-hidden="true" />
                    </button>
                  </div>
                );
              }) : (
                <div className="prompt-metadata-dialog__empty">暂无{label}，可在上方快速新增。</div>
              )}
            </div>
            {error && <p className="form-error" role="alert">{error}</p>}
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>

      <AlertDialog.Root
        open={deleteTarget !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && busyId === null) setDeleteTarget(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
          <AlertDialog.Content className="dialog-content dialog-content--small workspace-dialog">
            <AlertDialog.Title>删除{label}</AlertDialog.Title>
            <AlertDialog.Description>
              “{deleteTarget?.name}”当前用于 {deleteTarget ? counts.get(deleteTarget.id) ?? 0 : 0} 条提示词。
              删除后提示词本身会保留，但会移除此{label}。
            </AlertDialog.Description>
            <div className="dialog-actions">
              <AlertDialog.Cancel className="button button--secondary" disabled={busyId !== null}>
                取消
              </AlertDialog.Cancel>
              <AlertDialog.Action
                className="button button--destructive"
                disabled={busyId !== null}
                onClick={(event) => {
                  event.preventDefault();
                  void confirmDelete();
                }}
              >
                删除
              </AlertDialog.Action>
            </div>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
