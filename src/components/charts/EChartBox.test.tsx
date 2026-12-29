import { act, StrictMode } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { createCommitHost } from "../../../test/react-commit-host";
import { EChartBox } from "./EChartBox";

const chart = vi.hoisted(() => ({
  setOption: vi.fn(), dispose: vi.fn(), resize: vi.fn(), init: vi.fn(),
}));
vi.mock("echarts/core", async importOriginal => ({
  ...await importOriginal<typeof import("echarts/core")>(),
  init: () => { chart.init(); return chart; },
}));

afterEach(() => { vi.clearAllMocks(); vi.unstubAllGlobals(); });

it("零尺寸时延后创建，恢复时使用最新数据，卸载后忽略观察器和旧绘制回调", async () => {
  const { root, container } = createCommitHost();
  const resize = new Set<() => void>();
  const themes = new Set<() => void>();
  const frames = new Map<number, () => void>();
  const observer = (active: Set<() => void>) => class {
    constructor(private callback: () => void) {}
    observe() { active.add(this.callback); }
    disconnect() { active.delete(this.callback); }
  };
  vi.stubGlobal("ResizeObserver", observer(resize));
  vi.stubGlobal("MutationObserver", observer(themes));
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => { frames.set(1, run); return 1; });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  window.getComputedStyle = () => ({ getPropertyValue: () => "" }) as unknown as CSSStyleDeclaration;
  const render = (text: string) => act(() => {
    root.render(<StrictMode><EChartBox buildOption={() => ({ title: { text } })} /></StrictMode>);
  });
  await render("旧值");
  await render("新值");
  expect(themes.size).toBe(1);
  expect(resize.size).toBe(1);
  expect(chart.init).not.toHaveBeenCalled();
  const notify = [...resize][0]!;
  const paint = () => {
    const frame = frames.get(1)!;
    frames.clear();
    frame();
  };
  const box = container.children[0]!;
  box.clientWidth = 320;
  notify();
  paint();
  expect(chart.init).not.toHaveBeenCalled();
  box.clientHeight = 200;
  notify();
  notify();
  paint();
  expect(chart.init).toHaveBeenCalledTimes(1);
  expect(chart.setOption).toHaveBeenCalledWith({ title: { text: "新值" } }, { notMerge: true });
  notify();
  paint();
  expect(chart.resize).not.toHaveBeenCalled();
  box.clientWidth = 480;
  notify();
  paint();
  expect(chart.resize).toHaveBeenCalledTimes(1);
  expect(chart.setOption).toHaveBeenCalledTimes(1);
  box.clientHeight = 0;
  await render("恢复");
  box.clientHeight = 200;
  notify();
  paint();
  expect(chart.setOption).toHaveBeenLastCalledWith({ title: { text: "恢复" } }, { notMerge: true });
  await act(() => themes.forEach(refresh => refresh()));
  expect(chart.setOption).toHaveBeenCalledTimes(3);
  notify();
  const late = frames.get(1)!;
  await act(() => root.unmount());
  expect(chart.dispose).toHaveBeenCalledTimes(1);
  expect(themes.size + resize.size + frames.size).toBe(0);
  late();
  notify();
  expect(frames.size).toBe(0);
  expect(chart.init).toHaveBeenCalledTimes(1);
});

it("SVG 支持仪表盘的三种系列、标题、图例操作和提示框", async () => {
  const { init } = await vi.importActual<typeof import("echarts/core")>("echarts/core");
  const instance = init(null, undefined, { renderer: "svg", ssr: true, width: 600, height: 260 });
  try {
    instance.setOption({
      title: { text: "使用趋势" }, legend: { top: 30 }, tooltip: { trigger: "axis" },
      xAxis: { type: "category", data: ["一", "二"] }, yAxis: { type: "value" },
      series: [
        { type: "line", name: "请求数", data: [1, 2] },
        { type: "bar", name: "耗时", data: [3, 1] },
        { type: "pie", name: "占比", data: [{ name: "工具", value: 1 }, { name: "其他", value: 3 }] },
      ],
    });
    const svg = instance.renderToSVGString();
    expect(svg).toContain("使用趋势");
    expect(svg).toContain("<path");
    expect(instance.getOption().series).toHaveLength(3);
    const onToggle = vi.fn();
    const onTip = vi.fn();
    instance.on("legendselectchanged", onToggle);
    instance.on("showTip", onTip);
    instance.dispatchAction({ type: "legendToggleSelect", name: "耗时" });
    instance.dispatchAction({ type: "showTip", seriesIndex: 0, dataIndex: 0 });
    expect(onToggle).toHaveBeenCalledWith(expect.objectContaining({ selected: expect.objectContaining({ 耗时: false }) }));
    expect(onTip).toHaveBeenCalled();
  } finally {
    instance.dispose();
  }
  expect(instance.isDisposed()).toBe(true);
});
