import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { LoaderCircle, Search } from "lucide-react";
import {
  type KeyboardEvent,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../components/ui";
import type { PromptEntry } from "../../lib/ipc/bindings";
import { promptErrorMessage } from "./ipc";
import { filterPrompts, promptContentExcerpt } from "./prompt-library";
import { promptLibraryQueryOptions } from "./prompt-preload";

type PromptPickerProps = {
  listId: string;
  onSelect: (prompt: PromptEntry) => void;
};

const promptRowHeight = 60;

export function PromptPicker({ listId, onSelect }: PromptPickerProps) {
  const libraryQuery = useQuery(promptLibraryQueryOptions());
  const library = libraryQuery.data;
  const [query, setQuery] = useState("");
  const [categoryId, setCategoryId] = useState("");
  const [tagId, setTagId] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const prompts = useMemo(
    () => filterPrompts(library?.prompts ?? [], {
      query,
      categoryId,
      tagId,
    }),
    [categoryId, library?.prompts, query, tagId],
  );
  const virtualizer = useVirtualizer({
    count: prompts.length,
    getScrollElement: () => scrollRef.current,
    getItemKey: (index) => prompts[index]?.id ?? index,
    estimateSize: () => promptRowHeight,
    overscan: 6,
  });
  const virtualRows = virtualizer.getVirtualItems();
  const resolvedActiveIndex = prompts.length > 0
    ? Math.min(Math.max(activeIndex, 0), prompts.length - 1)
    : -1;
  const activePrompt = resolvedActiveIndex >= 0 ? prompts[resolvedActiveIndex] : undefined;

  useEffect(() => {
    searchInputRef.current?.focus();
  }, []);

  useEffect(() => {
    setActiveIndex(prompts.length > 0 ? 0 : -1);
    virtualizer.scrollToOffset(0);
  }, [categoryId, prompts.length, query, tagId, virtualizer]);

  const selectActivePrompt = () => {
    const prompt = prompts[resolvedActiveIndex];
    if (prompt) onSelect(prompt);
  };

  const handleSearchKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing || prompts.length === 0) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const direction = event.key === "ArrowDown" ? 1 : -1;
      const currentIndex = resolvedActiveIndex >= 0
        ? resolvedActiveIndex
        : direction > 0
          ? -1
          : 0;
      const nextIndex =
        (currentIndex + direction + prompts.length) % prompts.length;
      setActiveIndex(nextIndex);
      virtualizer.scrollToIndex(nextIndex, { align: "auto" });
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      selectActivePrompt();
    }
  };

  return (
    <section className="prompt-picker" aria-label="选择提示词">
      <header className="prompt-picker__header">
        <label className="search-field prompt-picker__search">
          <Search aria-hidden="true" size={15} />
          <span className="sr-only">搜索提示词</span>
          <input
            ref={searchInputRef}
            type="search"
            aria-activedescendant={activePrompt ? `${listId}-option-${activePrompt.id}` : undefined}
            aria-controls={listId}
            aria-label="搜索提示词"
            aria-autocomplete="list"
            placeholder="搜索标题、内容、分类或标签…"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={handleSearchKeyDown}
          />
          <span className="prompt-picker__count" aria-live="polite">
            {libraryQuery.isPending
              ? "加载中"
              : libraryQuery.isError
                ? "加载失败"
                : `${prompts.length} 条`}
          </span>
        </label>
        <div className="prompt-picker__filters" aria-label="筛选提示词">
          <Select
            value={categoryId || "all"}
            onValueChange={(value) => setCategoryId(value === "all" ? "" : value)}
          >
            <SelectTrigger aria-label="按分类筛选提示词" size="sm">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">全部分类</SelectItem>
              {library?.categories.map((category) => (
                <SelectItem key={category.id} value={category.id}>
                  {category.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Select
            value={tagId || "all"}
            onValueChange={(value) => setTagId(value === "all" ? "" : value)}
          >
            <SelectTrigger aria-label="按标签筛选提示词" size="sm">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">全部标签</SelectItem>
              {library?.tags.map((tag) => (
                <SelectItem key={tag.id} value={tag.id}>
                  {tag.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      </header>

      {libraryQuery.isPending ? (
        <div className="prompt-picker__status" role="status">
          <LoaderCircle aria-hidden="true" className="is-spinning" size={16} />
          正在加载提示词…
        </div>
      ) : libraryQuery.isError ? (
        <div className="prompt-picker__status prompt-picker__status--error" role="alert">
          <span>{promptErrorMessage(libraryQuery.error)}</span>
          <button type="button" onClick={() => void libraryQuery.refetch()}>
            重试
          </button>
        </div>
      ) : prompts.length === 0 ? (
        <div className="prompt-picker__status">没有匹配的提示词</div>
      ) : (
        <div
          ref={scrollRef}
          className="prompt-picker__list"
          id={listId}
          role="listbox"
          aria-label="提示词列表"
        >
          <div
            className="prompt-picker__virtual-space"
            style={{ height: virtualizer.getTotalSize() }}
          >
            {virtualRows.map((virtualRow) => {
              const prompt = prompts[virtualRow.index];
              if (!prompt) return null;
              const optionId = `${listId}-option-${prompt.id}`;
              return (
                <div
                  className="prompt-picker__virtual-row"
                  key={prompt.id}
                  style={{
                    height: virtualRow.size,
                    transform: `translateY(${virtualRow.start}px)`,
                  }}
                >
                  <button
                    type="button"
                    aria-selected={virtualRow.index === resolvedActiveIndex}
                    className="prompt-picker__option"
                    id={optionId}
                    role="option"
                    title={prompt.title}
                    onClick={() => onSelect(prompt)}
                    onFocus={() => setActiveIndex(virtualRow.index)}
                    onPointerMove={() => setActiveIndex(virtualRow.index)}
                  >
                    <span className="prompt-picker__option-heading">
                      <strong>{prompt.title}</strong>
                      {prompt.category && (
                        <span className="prompt-picker__category">{prompt.category.name}</span>
                      )}
                    </span>
                    <span className="prompt-picker__excerpt">
                      {promptContentExcerpt(prompt.content, 120)}
                    </span>
                  </button>
                </div>
              );
            })}
          </div>
        </div>
      )}
    </section>
  );
}
