import { clsx } from "clsx";
import {
  useId,
  useMemo,
  useState,
  type FocusEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from "react";

import { useActiveAnchor } from "./use-active-anchor";

export type TOCItem = {
  depth: number;
  title: ReactNode;
  url: string;
};

export type TOCMinimapProps = {
  ariaLabel?: string | undefined;
  className?: string | undefined;
  items: readonly TOCItem[];
  onItemClick?: ((item: TOCItem, event: MouseEvent<HTMLAnchorElement>) => void) | undefined;
  scrollRoot?: HTMLElement | null | undefined;
};

function itemId(url: string): string {
  return url.replace(/^#/, "");
}

function scrollToHeading(url: string): void {
  const element = document.getElementById(itemId(url));
  if (!element) return;
  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  element.scrollIntoView({
    behavior: reduceMotion ? "auto" : "smooth",
    block: "start",
  });
}

export function TOCMinimap({
  ariaLabel = "回复内容目录",
  className,
  items,
  onItemClick,
  scrollRoot = null,
}: TOCMinimapProps) {
  const [open, setOpen] = useState(false);
  const panelId = useId();
  const itemIds = useMemo(() => items.map((item) => itemId(item.url)), [items]);
  const activeId = useActiveAnchor(itemIds, scrollRoot);

  if (items.length === 0) return null;

  const closeWhenFocusLeaves = (event: FocusEvent<HTMLDivElement>) => {
    const nextTarget = event.relatedTarget;
    if (!(nextTarget instanceof Node) || !event.currentTarget.contains(nextTarget)) {
      setOpen(false);
    }
  };
  const closeOnEscape = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Escape") return;
    event.preventDefault();
    setOpen(false);
    event.currentTarget.querySelector<HTMLButtonElement>(".ai-element-toc-minimap__trigger")?.focus();
  };

  return (
    <div
      className={clsx("ai-element-toc-minimap", className)}
      onBlur={closeWhenFocusLeaves}
      onKeyDown={closeOnEscape}
      onMouseEnter={() => setOpen(true)}
      onMouseLeave={() => setOpen(false)}
    >
      <button
        aria-controls={panelId}
        aria-expanded={open}
        aria-label={ariaLabel}
        className="ai-element-toc-minimap__trigger"
        onClick={() => setOpen((current) => !current)}
        onFocus={() => setOpen(true)}
        title={ariaLabel}
        type="button"
      >
        {items.map((item) => (
          <span
            aria-hidden
            className="ai-element-toc-minimap__bar"
            data-active={itemId(item.url) === activeId || undefined}
            data-depth={Math.min(6, Math.max(1, item.depth))}
            key={item.url}
          />
        ))}
      </button>
      {open && (
        <nav aria-label={ariaLabel} className="ai-element-toc-minimap__panel" id={panelId}>
          <ul>
            {items.map((item) => {
              const active = itemId(item.url) === activeId;
              return (
                <li data-depth={Math.min(6, Math.max(1, item.depth))} key={item.url}>
                  <a
                    aria-current={active ? "location" : undefined}
                    href={item.url}
                    onClick={(event) => {
                      event.preventDefault();
                      if (onItemClick) onItemClick(item, event);
                      else scrollToHeading(item.url);
                      setOpen(false);
                    }}
                    title={typeof item.title === "string" ? item.title : undefined}
                  >
                    {item.title}
                  </a>
                </li>
              );
            })}
          </ul>
        </nav>
      )}
    </div>
  );
}
