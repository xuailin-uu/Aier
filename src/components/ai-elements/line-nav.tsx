import { clsx } from "clsx";
import {
  memo,
  useEffect,
  useMemo,
  useRef,
  type MouseEvent,
  type Ref,
} from "react";

import { useActiveAnchor } from "./use-active-anchor";

export type LineNavItem = {
  title: string;
  href: string;
};

export type LineNavProps = {
  activeHref?: string | undefined;
  ariaLabel?: string | undefined;
  className?: string | undefined;
  items: readonly LineNavItem[];
  onItemClick?: ((item: LineNavItem, event: MouseEvent<HTMLAnchorElement>) => void) | undefined;
  scrollActiveIntoView?: boolean | undefined;
  scrollRoot?: HTMLElement | null | undefined;
};

function targetId(href: string): string {
  return href.replace(/^#/, "");
}

function scrollToTarget(href: string): void {
  const element = document.getElementById(targetId(href));
  if (!element) return;
  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  element.scrollIntoView({
    behavior: reduceMotion ? "auto" : "smooth",
    block: "start",
  });
}

export function LineNav({
  activeHref,
  ariaLabel = "页面导航",
  className,
  items,
  onItemClick,
  scrollActiveIntoView = true,
  scrollRoot = null,
}: LineNavProps) {
  const itemIds = useMemo(() => items.map((item) => targetId(item.href)), [items]);
  const trackedActiveId = useActiveAnchor(itemIds, scrollRoot);
  const resolvedActiveHref = activeHref ?? (trackedActiveId ? `#${trackedActiveId}` : undefined);
  const activeItemRef = useRef<HTMLAnchorElement | null>(null);

  useEffect(() => {
    if (!scrollActiveIntoView) return;
    activeItemRef.current?.scrollIntoView({ block: "nearest" });
  }, [resolvedActiveHref, scrollActiveIntoView]);

  if (items.length === 0) return null;

  return (
    <nav aria-label={ariaLabel} className={clsx("ai-element-line-nav", className)}>
      {items.map((item) => {
        const active = item.href === resolvedActiveHref;
        return (
          <LineNavLink
            active={active}
            href={item.href}
            item={item}
            key={item.href}
            onClick={(event) => {
              event.preventDefault();
              if (onItemClick) onItemClick(item, event);
              else scrollToTarget(item.href);
            }}
            ref={active ? activeItemRef : undefined}
          />
        );
      })}
    </nav>
  );
}

const LineNavLink = memo(function LineNavLink({
  active,
  href,
  item,
  onClick,
  ref,
}: {
  active: boolean;
  href: string;
  item: LineNavItem;
  onClick: (event: MouseEvent<HTMLAnchorElement>) => void;
  ref?: Ref<HTMLAnchorElement> | undefined;
}) {
  return (
    <a
      aria-current={active ? "location" : undefined}
      className="ai-element-line-nav__item"
      href={href}
      onClick={onClick}
      ref={ref}
      title={item.title}
    >
      <span aria-hidden className="ai-element-line-nav__marker" />
      <span className="ai-element-line-nav__label">{item.title}</span>
    </a>
  );
});
