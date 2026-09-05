import { lazy, Suspense } from "react";
import { X } from "lucide-react";
import { Dialog } from "radix-ui";

import type { PromptEntry } from "../../lib/ipc/bindings";
import { loadPromptMarkdownModule } from "./prompt-preload";

const PromptMarkdownPreview = lazy(() =>
  loadPromptMarkdownModule().then((module) => ({ default: module.PromptMarkdownPreview })),
);

type PromptPreviewDialogProps = {
  onOpenChange: (open: boolean) => void;
  open: boolean;
  prompt: PromptEntry | null;
};

export function PromptPreviewDialog({
  onOpenChange,
  open,
  prompt,
}: PromptPreviewDialogProps) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content prompt-preview-dialog workspace-dialog">
          <header className="dialog-header">
            <div>
              <Dialog.Title>{prompt?.title ?? "提示词预览"}</Dialog.Title>
              <Dialog.Description>
                {prompt?.category?.name ?? "未分类"} · 只读 Markdown 预览
              </Dialog.Description>
            </div>
            <Dialog.Close className="icon-button" aria-label="关闭预览">
              <X size={16} aria-hidden="true" />
            </Dialog.Close>
          </header>

          {prompt && (
            <>
              {prompt.tags.length > 0 && (
                <div className="prompt-preview-dialog__tags" aria-label="提示词标签">
                  {prompt.tags.map((tag) => <span key={tag.id}>#{tag.name}</span>)}
                </div>
              )}
              <div className="prompt-preview-dialog__content">
                <Suspense fallback={<p>正在加载 Markdown 预览…</p>}>
                  <PromptMarkdownPreview id={`prompt-dialog-${prompt.id}`} value={prompt.content} />
                </Suspense>
              </div>
            </>
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
