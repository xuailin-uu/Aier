import { lazy, type ComponentType } from "react";

type ElementPaginationProps = {
  className?: string;
  currentPage?: number;
  layout?: string;
  pageCount?: number;
  pageSize?: number;
  small?: boolean;
  total?: number;
  onCurrentChange?: (page: number) => void;
};

// Element React 1.4.34 touches browser globals while loading Pagination.
// Defer that official component until the settings UI renders in the WebView.
export const ElementPagination = lazy(async () => {
  const paginationModule = await import(
    "element-react/dist/npm/es6/src/pagination/Pagination.js"
  );

  return {
    default: paginationModule.default as unknown as ComponentType<ElementPaginationProps>,
  };
});
