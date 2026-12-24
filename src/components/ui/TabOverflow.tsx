import { useEffect, useState, type ReactNode } from "react";
import { ChevronDown } from "lucide-react";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "./DropdownMenu";

export function useTabOverflow<T>(
  items: readonly T[], active: string | null, getKey: (item: T) => string, maxVisible = 8,
) {
  const [element, strip] = useState<HTMLDivElement | null>(null);
  const [widths, setWidths] = useState({ available: 0, minimum: 0, more: 0, gap: 0 });
  useEffect(() => {
    if (!element) return;
    function measure() {
      if (!element) return;
      const css = getComputedStyle(element);
      setWidths({
        available: element.clientWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight),
        minimum: parseFloat(css.getPropertyValue("--tab-strip-min-width")),
        more: parseFloat(css.getPropertyValue("--tab-strip-more-width")),
        gap: parseFloat(css.getPropertyValue("--tab-strip-gap")),
      });
    }
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    measure();
    return () => observer.disconnect();
  }, [element]);
  const { available, minimum, more, gap } = widths;
  function capacity(width: number) {
    return Math.max(1, Math.min(maxVisible, Math.floor((width + gap) / (minimum + gap))));
  }
  const fit = available && minimum ? capacity(available) : maxVisible;
  const count = items.length > fit && available ? capacity(available - more - gap) : fit;
  const selected = items.find(item => getKey(item) === active);
  const visible = items.slice(0, count);
  if (selected && items.indexOf(selected) >= count) visible[count - 1] = selected;
  const keys = new Set(visible.map(getKey));
  return { strip, visible, hidden: items.filter(item => !keys.has(getKey(item))) };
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
