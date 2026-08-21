import { lazy, Suspense, useEffect, useState, type FormEvent } from "react";
import { Eye, FilePenLine, X } from "lucide-react";
import { Dialog, Tabs } from "radix-ui";

import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../components/ui";
import type {
  PromptCategory,
  PromptEntry,
  PromptTag,
} from "../../lib/ipc/bindings";

const MarkdownPreview = lazy(() =>
  import("../../components/markdown").then((module) => ({ default: module.MarkdownPreview })),
);

export type PromptEditorValue = {
  categoryId: string | null;
  content: string;
  tagIds: string[];
  title: string;
};

type PromptEditorDialogProps = {
  busy: boolean;
  categories: PromptCategory[];
  onOpenChange: (open: boolean) => void;
  onSubmit: (value: PromptEditorValue) => Promise<void>;
  open: boolean;
  prompt: PromptEntry | null;
  tags: PromptTag[];
};

const emptyValue: PromptEditorValue = {
  categoryId: null,
  content: "",
  tagIds: [],
  title: "",
};

export function PromptEditorDialog({
  busy,
  categories,
  onOpenChange,
  onSubmit,
  open,
  prompt,
  tags,
}: PromptEditorDialogProps) {
  const [value, setValue] = useState<PromptEditorValue>(emptyValue);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setValue(
      prompt
        ? {
            categoryId: prompt.category?.id ?? null,
            content: prompt.content,
            tagIds: prompt.tags.map((tag) => tag.id),
            title: prompt.title,
          }
        : emptyValue,
    );
    setError(null);
  }, [open, prompt]);

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!value.title.trim()) {
      setError("请输入提示词标题");
      return;
    }
    if (!value.content.trim()) {
      setError("请输入 Markdown 提示词内容");
      return;
    }
    setError(null);
    try {
      await onSubmit(value);
    } catch (submitError) {
      setError(submitError instanceof Error ? submitError.message : "保存提示词失败");
    }
  };

  const toggleTag = (tagId: string, checked: boolean) => {
    setValue((current) => ({
      ...current,
      tagIds: checked
        ? [...current.tagIds, tagId]
        : current.tagIds.filter((candidate) => candidate !== tagId),
    }));
  };

  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content prompt-editor-dialog">
          <form onSubmit={(event) => void submit(event)}>
            <header className="dialog-header">
              <div>
                <Dialog.Title>{prompt ? "编辑提示词" : "新建提示词"}</Dialog.Title>
                <Dialog.Description>
                  使用 Markdown 编写内容，可随时切换预览确认结构。
                </Dialog.Description>
              </div>
              <Dialog.Close className="icon-button" aria-label="关闭">
                <X size={16} aria-hidden="true" />
              </Dialog.Close>
            </header>

            <div className="prompt-editor-dialog__metadata">
              <label className="field-label">
                标题
                <input
                  autoFocus
                  maxLength={120}
                  value={value.title}
                  onChange={(event) =>
                    setValue((current) => ({ ...current, title: event.target.value }))
                  }
                />
              </label>
              <div className="field-label">
                <span>分类</span>
                <Select
                  value={value.categoryId ?? "uncategorized"}
                  onValueChange={(categoryId) =>
                    setValue((current) => ({
                      ...current,
                      categoryId: categoryId === "uncategorized" ? null : categoryId,
                    }))
                  }
                >
                  <SelectTrigger className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="uncategorized">未分类</SelectItem>
                  {categories.map((category) => (
                    <SelectItem value={category.id} key={category.id}>
                      {category.name}
                    </SelectItem>
                  ))}
                  </SelectContent>
                </Select>
              </div>
            </div>

            <fieldset className="prompt-tag-picker">
              <legend>标签（最多 12 个）</legend>
              {tags.length > 0 ? (
                <div className="prompt-tag-picker__items">
                  {tags.map((tag) => {
                    const checked = value.tagIds.includes(tag.id);
                    return (
                      <label className={checked ? "is-checked" : undefined} key={tag.id}>
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={!checked && value.tagIds.length >= 12}
                          onChange={(event) => toggleTag(tag.id, event.target.checked)}
                        />
                        <span>{tag.name}</span>
                      </label>
                    );
                  })}
                </div>
              ) : (
                <p>暂未创建标签，可在提示词页面使用“管理标签”快速添加。</p>
              )}
            </fieldset>

            <Tabs.Root className="prompt-markdown-tabs" defaultValue="edit">
              <Tabs.List aria-label="提示词内容模式">
                <Tabs.Trigger value="edit">
                  <FilePenLine size={14} aria-hidden="true" />
                  编辑
                </Tabs.Trigger>
                <Tabs.Trigger value="preview">
                  <Eye size={14} aria-hidden="true" />
                  预览
                </Tabs.Trigger>
              </Tabs.List>
              <Tabs.Content value="edit">
                <label className="field-label">
                  Markdown 内容
                  <textarea
                    maxLength={131_072}
                    spellCheck={false}
                    value={value.content}
                    onChange={(event) =>
                      setValue((current) => ({ ...current, content: event.target.value }))
                    }
                  />
                </label>
              </Tabs.Content>
              <Tabs.Content value="preview">
                <div className="prompt-markdown-preview">
                  {value.content.trim() ? (
                    <Suspense fallback={<p>正在加载 Markdown 预览…</p>}>
                      <MarkdownPreview content={value.content} />
                    </Suspense>
                  ) : (
                    <p>输入 Markdown 后可在这里查看预览。</p>
                  )}
                </div>
              </Tabs.Content>
            </Tabs.Root>

            {error && <p className="form-error" role="alert">{error}</p>}
            <div className="dialog-actions">
              <Dialog.Close className="button button--secondary" disabled={busy}>
                取消
              </Dialog.Close>
              <button className="button button--primary" type="submit" disabled={busy}>
                {busy ? "保存中…" : "保存提示词"}
              </button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
