import { useEffect, useRef, useState } from "react";
import * as echarts from "echarts";
import type { ECharts, EChartsOption } from "echarts";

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

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const instance = echarts.init(el, undefined, { renderer: "svg" });
    chartRef.current = instance;

    let rafId: number | undefined;
    const resizeObserver = new ResizeObserver(() => {
      if (rafId !== undefined) cancelAnimationFrame(rafId);
      rafId = requestAnimationFrame(() => {
        rafId = undefined;
        instance.resize();
      });
    });
    resizeObserver.observe(el);

    return () => {
      if (rafId !== undefined) cancelAnimationFrame(rafId);
      resizeObserver.disconnect();
      instance.dispose();
      chartRef.current = null;
    };
  }, []);

  useEffect(() => {
    const instance = chartRef.current;
    if (!instance) return;
    const palette = readChartPalette();
    const option = buildOption(palette);
    instance.setOption(option, { notMerge: true });
  }, [buildOption, themeVersion]);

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
