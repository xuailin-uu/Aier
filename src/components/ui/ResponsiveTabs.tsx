import {
  Children, Fragment, cloneElement, createContext, isValidElement, useContext, useLayoutEffect, useRef, useState,
  type ComponentProps, type ReactElement, type ReactNode,
} from "react";
import { Tabs } from "radix-ui";
import { cn } from "../../lib/cn";
import { MoreTabs } from "./TabOverflow";
import "./responsive-tabs.css";

const TabSelection = createContext<{ value: string; select: (value: string) => void } | null>(null);

export function Root({ value, defaultValue = "", onValueChange, ...props }: ComponentProps<typeof Tabs.Root>) {
  const [selected, setSelected] = useState(defaultValue);
  const select = (next: string) => {
    if (value === undefined) setSelected(next);
    onValueChange?.(next);
  };
  return <TabSelection.Provider value={{ value: value ?? selected, select }}>
    <Tabs.Root {...props} value={value ?? selected} onValueChange={select} />
  </TabSelection.Provider>;
}

type TriggerProps = ComponentProps<typeof Tabs.Trigger> & { "data-tab-overflow"?: boolean; "data-tab-value"?: string };

function tabTriggers(children: ReactNode): ReactElement<TriggerProps>[] {
  const result: ReactElement<TriggerProps>[] = [];
  Children.forEach(children, child => {
    if (!isValidElement<{ children?: ReactNode }>(child)) return;
    if (child.type === Fragment) result.push(...tabTriggers(child.props.children));
    else if (child.type === Tabs.Trigger) result.push(child as ReactElement<TriggerProps>);
  });
  return result;
}

type ListProps = ComponentProps<typeof Tabs.List> & { variant?: "segmented" | "underline" };

export function List({ children, variant = "segmented", ...props }: ListProps) {
  const selection = useContext(TabSelection);
  const strip = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [hidden, setHidden] = useState<string[]>([]);
  const tabs = tabTriggers(children);
  const active = selection?.value;

  useLayoutEffect(() => {
    const parent = strip.current;
    const element = list.current;
    if (!parent || !element) return;
    const triggers = Array.from(element.querySelectorAll<HTMLElement>("[data-tab-value]"));
    const measure = () => {
      // Keep fractional CSS pixels on both sides of the fit comparison.
      const stripWidth = parent.getBoundingClientRect().width;
      if (!stripWidth) return;
      const css = getComputedStyle(element);
      const gap = parseFloat(css.columnGap) || 0;
      const available = stripWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight)
        - parseFloat(css.borderLeftWidth) - parseFloat(css.borderRightWidth);
      const entries = triggers.map(button => ({ value: button.dataset.tabValue!, width: button.getBoundingClientRect().width + gap }));
      const width = entries.reduce((sum, entry) => sum + entry.width, -gap);
      const overflow = width > available;
      const stripStyle = getComputedStyle(parent);
      const moreWidth = parseFloat(stripStyle.getPropertyValue("--tab-strip-more-width")) + parseFloat(stripStyle.columnGap);
      const activeEntry = entries.find(entry => entry.value === active) ?? entries[0];
      let remaining = available - moreWidth - (activeEntry?.width ?? 0) + gap;
      const next = overflow ? entries.filter(entry => {
        if (entry === activeEntry) return false;
        if (entry.width <= remaining) {
          remaining -= entry.width;
          return false;
        }
        return true;
      }).map(entry => entry.value) : [];
      setHidden(current => current.length === next.length && current.every((value, index) => value === next[index]) ? current : next);
    };
    const observer = new ResizeObserver(measure);
    observer.observe(parent);
    triggers.forEach(trigger => observer.observe(trigger));
    measure();
    return () => observer.disconnect();
  }, [children, active, variant]);

  const className = cn(variant === "underline" ? "ui-tabs-underline" : "ui-segments", props.className);
  if (!selection) return <Tabs.List {...props} className={className}>{children}</Tabs.List>;
  return <div ref={strip} className="tab-strip tab-strip--intrinsic">
    <Tabs.List {...props} className={className} ref={list}>{tabs.map(tab => cloneElement<TriggerProps>(tab, {
      key: tab.props.value,
      "data-tab-value": tab.props.value,
      "data-tab-overflow": hidden.includes(tab.props.value),
    }))}</Tabs.List>
    <MoreTabs tabs={tabs.filter(tab => hidden.includes(tab.props.value))} getKey={tab => tab.props.value}
      label={"更多" + (props["aria-label"] ?? "标签页")} disabled={tab => !!tab.props.disabled}
      render={tab => <span>{tab.props.children}</span>} onSelect={tab => selection.select(tab.props.value)} />
  </div>;
}

export const Trigger = Tabs.Trigger;
export const Content = Tabs.Content;
