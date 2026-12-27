import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceTabLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import * as Tabs from "../../components/ui/ResponsiveTabs";
import { lazy, Suspense, useEffect, useRef, useState, type FormEvent } from "react";
import { ChevronLeft, Eye, FilePenLine, Save } from "lucide-react";


import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../components/ui";
import type { WangMarkdownEditorHandle } from "../quick-drafts/markdown-editor";
import type {
  PromptCategory,
  PromptEntry,
  PromptTag,
} from "../../lib/ipc/bindings";
import { loadPromptEditorModule, loadPromptMarkdownModule } from "./prompt-preload";

const WangMarkdownEditor = lazy(() =>
  loadPromptEditorModule().then((module) => ({ default: module.WangMarkdownEditor })),
);
const PromptMarkdownPreview = lazy(() =>
  loadPromptMarkdownModule().then((module) => ({ default: module.PromptMarkdownPreview })),
);

export type PromptEditorValue = {
  categoryId: string | null;
  content: string;
  tagIds: string[];
  title: string;
};

type PromptEditorPageProps = {
  busy: boolean;
  categories: PromptCategory[];
  onBack: () => void;
  onSubmit: (value: PromptEditorValue) => Promise<void>;
  prompt: PromptEntry | null;
  tags: PromptTag[];
};

const emptyValue: PromptEditorValue = {
  categoryId: null,
  content: "",
  tagIds: [],
  title: "",
};
const promptContentMaxLength = 131_072;

function valueFromPrompt(prompt: PromptEntry | null): PromptEditorValue {
  return prompt
    ? {
        categoryId: prompt.category?.id ?? null,
        content: prompt.content,
        tagIds: prompt.tags.map((tag) => tag.id),
        title: prompt.title,
      }
    : emptyValue;
}

export function PromptEditorPage({
  busy,
  categories,
  onBack,
  onSubmit,
  prompt,
  tags,
}: PromptEditorPageProps) {
  const [value, setValue] = useState<PromptEditorValue>(() => valueFromPrompt(prompt));
  const visible = useWorkspaceVisible();
  const original = valueFromPrompt(prompt);
  const dirty = value.title !== original.title || value.categoryId !== original.categoryId ||
    value.content !== original.content || value.tagIds.length !== original.tagIds.length ||
    value.tagIds.some((tag, index) => tag !== original.tagIds[index]);
  // An editor can still own pending HTML, an IME composition or undo history
  // even before onChange emits Markdown. Keep that consumer until handoff.
  useWorkspaceTabLease("/ai/prompt", !dirty);
  const [error, setError] = useState<string | null>(null);
  const formRef = useRef<HTMLFormElement>(null);
  const markdownEditorRef = useRef<WangMarkdownEditorHandle>(null);
  useWorkspaceTabDraft("/ai/prompt", () => dirty || !!markdownEditorRef.current?.hasPendingChanges(),
    "提示词有未保存的修改。", onBack);

  useEffect(() => {
    setValue(valueFromPrompt(prompt));
    setError(null);
  }, [prompt]);

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const content = markdownEditorRef.current?.flush() ?? value.content;
    const nextValue = content === value.content ? value : { ...value, content };
    if (nextValue !== value) setValue(nextValue);
    if (!nextValue.title.trim()) {
      setError("请输入提示词标题");
      return;
    }
    if (!nextValue.content.trim()) {
      setError("请输入 Markdown 提示词内容");
      return;
    }
    setError(null);
    try {
      await onSubmit(nextValue);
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
    <section className="prompt-editor-page" aria-labelledby="prompt-editor-title">
      <form ref={formRef} onSubmit={(event) => void submit(event)}>
        <header className="prompt-editor-page__header">
          <button
            className="prompt-editor-page__back"
            type="button"
            disabled={busy}
            aria-label="返回提示词列表"
            title="返回提示词列表"
            onClick={onBack}
          >
            <ChevronLeft size={18} strokeWidth={1.8} aria-hidden="true" />
          </button>
          <div className="prompt-editor-page__heading">
            <h1 id="prompt-editor-title">{prompt ? "编辑提示词" : "新建提示词"}</h1>
          </div>
          <button className="button button--primary" type="submit" disabled={busy}>
            <Save size={15} aria-hidden="true" />
            {busy ? "保存中…" : "保存提示词"}
          </button>
        </header>

        <div className="prompt-editor-page__metadata">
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

          <fieldset className="prompt-tag-picker prompt-editor-page__tags">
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
              <p>暂未创建标签</p>
            )}
          </fieldset>
        </div>

        <Tabs.Root className="prompt-markdown-tabs prompt-editor-page__workspace" defaultValue="edit">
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
            <Suspense fallback={<div className="loading-state prompt-markdown-loading" role="status">正在加载 Markdown 编辑器…</div>}>
              <WangMarkdownEditor
                ref={markdownEditorRef}
                ariaLabel="提示词 Markdown 内容"
                className="prompt-wang-markdown-editor"
                disabled={busy}
                maxLength={promptContentMaxLength}
                value={value.content}
                onChange={(content) => setValue((current) => ({ ...current, content }))}
                onSave={() => formRef.current?.requestSubmit()}
                placeholder="输入 Markdown 提示词内容…"
              />
            </Suspense>
          </Tabs.Content>
          <Tabs.Content className="prompt-editor-page__preview-panel" value="preview">
            <div className="prompt-markdown-preview">
              {visible && value.content.trim() ? (
                <Suspense fallback={<p>正在加载 Markdown 预览…</p>}>
                  <PromptMarkdownPreview id="prompt-editor-preview" value={value.content} />
                </Suspense>
              ) : (
                <p>输入 Markdown 后可在这里查看预览。</p>
              )}
            </div>
          </Tabs.Content>
        </Tabs.Root>

        {error && <p className="form-error prompt-editor-page__error" role="alert">{error}</p>}
      </form>
    </section>
  );
}
