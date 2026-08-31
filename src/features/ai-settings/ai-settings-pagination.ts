export const AI_SETTINGS_PAGE_SIZE = 10;

export function pageItems<T>(items: readonly T[], requestedPage: number) {
  const pageCount = Math.max(1, Math.ceil(items.length / AI_SETTINGS_PAGE_SIZE));
  const currentPage = Math.min(Math.max(Math.trunc(requestedPage) || 1, 1), pageCount);
  const start = (currentPage - 1) * AI_SETTINGS_PAGE_SIZE;

  return {
    currentPage,
    pageCount,
    items: items.slice(start, start + AI_SETTINGS_PAGE_SIZE),
  };
}
