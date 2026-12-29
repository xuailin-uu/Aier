import { useLayoutEffect, useState, type ReactNode } from "react";
import { ChevronDown } from "lucide-react";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "./DropdownMenu";

export function useTabOverflow<T>(
  items: readonly T[], active: string | null, getKey: (item: T) => string,
) {
  const [element, strip] = useState<HTMLDivElement | null>(null);
  const [widths, setWidths] = useState({ available: 0, minimum: 0, more: 0, gap: 0 });
  useLayoutEffect(() => {
    if (!element) return;
    const measure = () => {
      const css = getComputedStyle(element);
      const available = element.getBoundingClientRect().width
        - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight)
        - parseFloat(css.borderLeftWidth) - parseFloat(css.borderRightWidth);
      setWidths({
        available,
        minimum: parseFloat(css.getPropertyValue("--tab-strip-min-width")),
        more: parseFloat(css.getPropertyValue("--tab-strip-more-width")),
        gap: parseFloat(css.getPropertyValue("--tab-strip-gap")),
      });
    };
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    measure();
    return () => observer.disconnect();
  }, [element]);
  return { strip, ...partitionTabs(items, active, getKey, widths) };
}

export function partitionTabs<T>(
  items: readonly T[], active: string | null, getKey: (item: T) => string,
  { available, minimum, more, gap }: { available: number; minimum: number; more: number; gap: number },
) {
  // Before the first measurement keep just the active tab mounted in the strip.
  const capacity = (width: number) => minimum > 0
    ? Math.max(1, Math.floor((width + gap) / (minimum + gap)))
    : 1;
  const fit = capacity(available);
  const count = items.length > fit ? capacity(available - more - gap) : fit;
  const visible = items.slice(0, count);
  const selected = items.findIndex(item => getKey(item) === active);
  if (selected < count) return { visible, hidden: items.slice(count) };
  visible[count - 1] = items[selected]!;
  return { visible, hidden: [...items.slice(count - 1, selected), ...items.slice(selected + 1)] };
}

export function MoreTabs<T>({ tabs, getKey, label, render, onSelect, disabled }: {
  tabs: readonly T[];
  getKey: (tab: T) => string;
  label: string;
  render: (tab: T) => ReactNode;
  onSelect: (tab: T) => void;
  disabled?: (tab: T) => boolean;
}) {
  if (!tabs.length) return null;
  return <DropdownMenu>
    <DropdownMenuTrigger asChild>
      <button type="button" className="icon-button tab-strip__more" aria-label={label} title={label}><ChevronDown size={16} /></button>
    </DropdownMenuTrigger>
    <DropdownMenuContent className="tab-strip__menu" align="end" aria-label={label}>
      {tabs.map(tab => <DropdownMenuItem key={getKey(tab)} disabled={disabled?.(tab) ?? false} onSelect={() => onSelect(tab)}>{render(tab)}</DropdownMenuItem>)}
    </DropdownMenuContent>
  </DropdownMenu>;
}
