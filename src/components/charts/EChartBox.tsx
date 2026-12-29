import { useEffect, useEffectEvent, useRef, useState } from "react";
import { init, use } from "echarts/core";
import { BarChart, LineChart, PieChart } from "echarts/charts";
import { AxisPointerComponent, GridComponent, LegendComponent, TitleComponent, TooltipComponent } from "echarts/components";
import { LabelLayout } from "echarts/features";
import { SVGRenderer } from "echarts/renderers";
import type { ECharts, EChartsOption } from "echarts";

// Register the series and interactions used by the shared usage dashboard.
// The SVG renderer and all chart code stay in the on-demand chart graph.
use([SVGRenderer, LineChart, BarChart, PieChart, GridComponent, TooltipComponent,
  AxisPointerComponent, TitleComponent, LegendComponent, LabelLayout]);

export type ChartPalette = {
  foreground: string;
  mutedForeground: string;
  border: string;
  card: string;
  popover: string;
  popoverForeground: string;
  primary: string;
  success: string;
  warning: string;
  destructive: string;
  info: string;
  blue: string;
  cyan: string;
  green: string;
  amber: string;
  purple: string;
  rose: string;
  series: string[];
};

function readToken(style: CSSStyleDeclaration, name: string, fallback: string): string {
  const value = style.getPropertyValue(name).trim();
  return value || fallback;
}

/**
 * Resolve DESIGN.md semantic tokens from the live root theme so ECharts
 * canvases adapt cleanly to Light / Dark / System without hardcoded colors.
 */
export function readChartPalette(): ChartPalette {
  if (typeof window === "undefined" || typeof document === "undefined") {
    return {
      foreground: "currentColor",
      mutedForeground: "currentColor",
      border: "currentColor",
      card: "transparent",
      popover: "transparent",
      popoverForeground: "currentColor",
      primary: "currentColor",
      success: "currentColor",
      warning: "currentColor",
      destructive: "currentColor",
      info: "currentColor",
      blue: "currentColor",
      cyan: "currentColor",
      green: "currentColor",
      amber: "currentColor",
      purple: "currentColor",
      rose: "currentColor",
      series: ["currentColor"],
    };
  }
  const style = window.getComputedStyle(document.documentElement);
  const blue = readToken(style, "--decorative-blue", readToken(style, "--primary", "CanvasText"));
  const green = readToken(style, "--decorative-green", readToken(style, "--success", "CanvasText"));
  const cyan = readToken(style, "--decorative-cyan", blue);
  const amber = readToken(style, "--decorative-amber", readToken(style, "--warning", "CanvasText"));
  const purple = readToken(style, "--decorative-purple", blue);
  const rose = readToken(style, "--decorative-rose", readToken(style, "--destructive", "CanvasText"));
  return {
    foreground: readToken(style, "--foreground", "CanvasText"),
    mutedForeground: readToken(style, "--muted-foreground", "GrayText"),
    border: readToken(style, "--border", "GrayText"),
    card: readToken(style, "--card", "Canvas"),
    popover: readToken(style, "--popover", "Canvas"),
    popoverForeground: readToken(style, "--popover-foreground", "CanvasText"),
    primary: readToken(style, "--primary", blue),
    success: readToken(style, "--success", green),
    warning: readToken(style, "--warning", amber),
    destructive: readToken(style, "--destructive", rose),
    info: readToken(style, "--info", blue),
    blue,
    cyan,
    green,
    amber,
    purple,
    rose,
    series: [blue, green, cyan, amber, purple, rose],
  };
}

export function useThemeVersion(): number {
  const [version, setVersion] = useState(0);
  useEffect(() => {
    if (typeof document === "undefined") return;
    const observer = new MutationObserver(() => {
      setVersion((v) => v + 1);
    });
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    return () => observer.disconnect();
  }, []);
  return version;
}

type EChartBoxProps = {
  buildOption: (palette: ChartPalette) => EChartsOption;
  className?: string;
  height?: number | string;
  ariaLabel?: string;
};

export function EChartBox({
  buildOption,
  className,
  height = 240,
  ariaLabel,
}: EChartBoxProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const chartRef = useRef<ECharts | null>(null);
  const themeVersion = useThemeVersion();
  const stale = useRef(true);
  const size = useRef({ width: 0, height: 0 });

  // The first visible ResizeObserver delivery can arrive after data or theme
  // changes. Use the latest committed option and never start a zero-size SVG.
  const draw = useEffectEvent((resize: boolean) => {
    if (!resize) stale.current = true;
    const el = containerRef.current;
    if (!el) return;
    const { clientWidth: width, clientHeight: height } = el;
    if (!width || !height) return;
    const current = chartRef.current;
    // The observer also reports the initial size after init has drawn it.
    if (current && (size.current.width !== width || size.current.height !== height)) {
      current.resize();
    }
    size.current = { width, height };
    if (resize && current && !stale.current) return;
    chartRef.current ??= init(el, undefined, { renderer: "svg" });
    chartRef.current.setOption(buildOption(readChartPalette()), { notMerge: true });
    stale.current = false;
  });

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    let active = true;
    let rafId: number | undefined;
    const resizeObserver = new ResizeObserver(() => {
      if (!active || rafId !== undefined) return;
      rafId = requestAnimationFrame(() => {
        rafId = undefined;
        if (active) draw(true);
      });
    });
    resizeObserver.observe(el);

    return () => {
      active = false;
      if (rafId !== undefined) cancelAnimationFrame(rafId);
      resizeObserver.disconnect();
      chartRef.current?.dispose();
      chartRef.current = null;
    };
  }, []);

  useEffect(() => { draw(false); }, [buildOption, themeVersion]);

  return (
    <div
      ref={containerRef}
      className={className}
      role="img"
      aria-label={ariaLabel}
      style={{
        width: "100%",
        height: typeof height === "number" ? `${height}px` : height,
        minWidth: 0,
      }}
    />
  );
}
