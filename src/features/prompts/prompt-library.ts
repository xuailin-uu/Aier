import type { PromptEntry } from "../../lib/ipc/bindings";

export type PromptFilters = {
  categoryId: string;
  query: string;
  tagId: string;
};

export function filterPrompts(
  prompts: readonly PromptEntry[],
  filters: PromptFilters,
): PromptEntry[] {
  const query = filters.query.trim().toLocaleLowerCase();
  return prompts.filter((prompt) => {
    if (filters.categoryId && prompt.category?.id !== filters.categoryId) return false;
    if (filters.tagId && !prompt.tags.some((tag) => tag.id === filters.tagId)) return false;
    if (!query) return true;
    const searchable = [
      prompt.title,
      prompt.content,
      prompt.category?.name ?? "",
      ...prompt.tags.map((tag) => tag.name),
    ]
      .join("\n")
      .toLocaleLowerCase();
    return searchable.includes(query);
  });
}

export function promptContentExcerpt(content: string, maxChars = 280): string {
  const compact = content.replace(/\r\n/g, "\n").trim();
  if (compact.length <= maxChars) return compact;
  return `${compact.slice(0, maxChars).trimEnd()}…`;
}

export type PromptPaginationItem = number | "start-ellipsis" | "end-ellipsis";

export function promptPaginationItems(
  currentPage: number,
  pageCount: number,
): PromptPaginationItem[] {
  if (pageCount <= 7) return Array.from({ length: pageCount }, (_, index) => index);
  if (currentPage <= 3) return [0, 1, 2, 3, 4, "end-ellipsis", pageCount - 1];
  if (currentPage >= pageCount - 4) {
    return [
      0,
      "start-ellipsis",
      pageCount - 5,
      pageCount - 4,
      pageCount - 3,
      pageCount - 2,
      pageCount - 1,
    ];
  }
  return [
    0,
    "start-ellipsis",
    currentPage - 1,
    currentPage,
    currentPage + 1,
    "end-ellipsis",
    pageCount - 1,
  ];
}
