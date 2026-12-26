import { Suspense } from "react";

import "element-theme-default/lib/icon.css";
import "element-theme-default/lib/pagination.css";

import { ElementPagination, SettingsFooter } from "../../components/ui";
import { AI_SETTINGS_PAGE_SIZE } from "./ai-settings-pagination";

export function AiSettingsPagination({
  ariaLabel,
  currentPage,
  onCurrentPageChange,
  total,
  pageSize = AI_SETTINGS_PAGE_SIZE,
}: {
  ariaLabel: string;
  currentPage: number;
  onCurrentPageChange: (page: number) => void;
  total: number;
  pageSize?: number;
}) {
  if (total === 0) return null;

  return (
    <SettingsFooter>
      <nav className="settings-pagination" aria-label={ariaLabel}>
        <Suspense fallback={null}>
          <ElementPagination
            currentPage={currentPage}
            layout="prev, pager, next, total"
            pageSize={pageSize}
            total={total}
            onCurrentChange={onCurrentPageChange}
          />
        </Suspense>
      </nav>
    </SettingsFooter>
  );
}
