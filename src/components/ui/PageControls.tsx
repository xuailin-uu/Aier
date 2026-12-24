import { ChevronLeft, ChevronRight } from "lucide-react";
import type { ReactNode } from "react";

type PageAction = {
  disabled: boolean;
  onClick: () => void;
  label?: string;
};

type PageControlsProps = {
  previous: PageAction;
  next: PageAction;
  children?: ReactNode;
};

export function PageControls({ previous, next, children }: PageControlsProps) {
  const previousLabel = previous.label ?? "上一页";
  const nextLabel = next.label ?? "下一页";
  return (
    <div className="page-controls">
      <button type="button" className="icon-button" aria-label={previousLabel} title={previousLabel}
        disabled={previous.disabled} onClick={previous.onClick}>
        <ChevronLeft size={16} aria-hidden="true" />
      </button>
      {children}
      <button type="button" className="icon-button" aria-label={nextLabel} title={nextLabel}
        disabled={next.disabled} onClick={next.onClick}>
        <ChevronRight size={16} aria-hidden="true" />
      </button>
    </div>
  );
}
