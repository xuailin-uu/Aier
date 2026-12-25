import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { rm } from "node:fs/promises";
import { delimiter, join } from "node:path";
import { pathToFileURL } from "node:url";
import { createServer } from "vite";
import { createBuildTempDir } from "./build-storage.mjs";

const entry = process.env.PATH.split(delimiter)
  .map(dir => join(dir, "..", "playwright", "index.mjs")).find(existsSync);
if (!entry) throw new Error("请使用 pnpm check:tabs 运行水平页签检查");
const { chromium } = await import(pathToFileURL(entry).href);
const cacheDir = await createBuildTempDir("responsive-tabs-");
const fixture = "/test/fixtures/responsive-tabs/index.html";
let server, browser;
try {
  server = await createServer({
    cacheDir,
    server: { host: "127.0.0.1", port: 0, hmr: false },
    optimizeDeps: { entries: [fixture.slice(1)] },
  });
  await server.listen();
  browser = await chromium.launch(process.platform === "win32" ? { channel: "msedge" } : {});
  const page = await browser.newPage({ reducedMotion: "reduce" });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.goto(new URL(fixture, server.resolvedUrls.local[0]).href);
  const network = page.locator("#network");
  const probe = page.locator("#probe");
  await page.getByRole("tablist", { name: "网络功能" }).waitFor();
  await probe.getByRole("tablist").waitFor();
  await page.evaluate(async () => { await document.fonts.ready; });

  // Allow ResizeObserver and the React update it schedules to finish before each assertion.
  async function resize(host, width) {
    await host.evaluate(async (element, width) => {
      element.style.width = width + "px";
      for (let frame = 0; frame < 3; frame++) await new Promise(requestAnimationFrame);
    }, width);
  }

  async function checkRow(host, names, description) {
    const row = await host.getByRole("tablist").evaluate(list => {
      const tabs = [...list.querySelectorAll('[role="tab"]')].filter(tab => tab.checkVisibility({ visibilityProperty: true }));
      const rect = list.getBoundingClientRect();
      const style = getComputedStyle(list);
      return {
        names: tabs.map(tab => tab.textContent),
        more: !!list.parentElement.querySelector('[aria-haspopup="menu"]'),
        aligned: tabs.every(tab => {
          const box = tab.getBoundingClientRect();
          return box.width > 0 && box.top === tabs[0].getBoundingClientRect().top
            && box.left >= rect.left && box.right <= rect.right && tab.scrollWidth <= tab.clientWidth;
        }),
        track: style.backgroundColor,
        width: rect.width,
        available: list.parentElement.getBoundingClientRect().width,
      };
    });
    console.log(description, JSON.stringify(row));
    assert.deepEqual(row.names, names, description + "：请修复 ResponsiveTabs.List 的可用宽度测量，禁止误折叠");
    assert.ok(row.aligned && !row.more, description + "：应完整同行显示且没有更多菜单");
    assert.notEqual(row.track, "rgba(0, 0, 0, 0)", "固定页签请用 ResponsiveTabs 默认分段背景");
  }

  const labels = ["流量与配置", "代理检测"];
  await resize(network, 900);
  await checkRow(network, labels, "系统网络首次打开");
  const actions = network.locator(".network-header-actions");
  assert.ok(await actions.evaluate(group => group.getBoundingClientRect().right <= group.parentElement.getBoundingClientRect().right),
    "网络页右侧操作不能被挤出标题栏");
  await resize(network, 260);
  assert.equal(await network.getByRole("button", { name: "更多网络功能" }).count(), 1, "应先实际触发溢出");
  await resize(network, 900);
  await checkRow(network, labels, "系统网络从分屏恢复");
  await resize(network, 320);
  await checkRow(network, labels, "系统右栏最小宽度");
  await resize(network, 900);
  const monitor = network.getByRole("tab", { name: labels[0] });
  const proxy = network.getByRole("tab", { name: labels[1] });
  await monitor.focus();
  await page.keyboard.press("ArrowRight");
  await network.getByRole("tab", { name: labels[1], selected: true }).waitFor();
  assert.ok(await proxy.evaluate(node => node.matches(":focus-visible") && getComputedStyle(node).outlineStyle !== "none"));
  await monitor.click();
  await network.getByRole("tab", { name: labels[0], selected: true }).waitFor();

  for (const [theme, scheme] of [["dark", "light"], ["light", "dark"], ["system", "light"], ["system", "dark"]]) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.evaluate(value => window.setTheme(value), theme);
    const resolved = theme === "system" ? scheme : theme;
    await page.locator(`html[data-theme="${resolved}"]`).waitFor();
    await proxy.hover();
    await page.mouse.down();
    try {
      assert.ok(await proxy.evaluate(node => node.matches(":active:hover")));
      await checkRow(network, labels, theme + "/" + scheme);
    } finally {
      await page.mouse.up();
    }
    await monitor.click();
  }

  const all = ["首页", "当前", "禁用"];
  const exact = await probe.getByRole("tablist").evaluate(list => {
    const css = getComputedStyle(list);
    const contentWidth = [...list.querySelectorAll('[role="tab"]')]
      .reduce((width, tab) => width + tab.getBoundingClientRect().width, 0);
    return contentWidth + parseFloat(css.paddingLeft) + parseFloat(css.paddingRight)
      + parseFloat(css.borderLeftWidth) + parseFloat(css.borderRightWidth);
  });
  await resize(probe, exact);
  await checkRow(probe, all, "小数像素恰好容纳");
  await resize(probe, exact - 1);
  assert.equal(await probe.getByRole("button", { name: "更多尺寸边界" }).count(), 1, "真实溢出必须保留更多菜单");
  assert.equal(await probe.getByRole("tab", { name: "当前", selected: true }).count(), 1);
  await probe.getByRole("button", { name: "更多尺寸边界" }).click();
  assert.ok(await page.getByRole("menuitem", { name: "禁用" }).isDisabled());
  await page.keyboard.press("Escape");
  await resize(probe, 600);
  await checkRow(probe, all, "恢复宽度后自动展开");
  assert.ok(await probe.getByRole("tab", { name: "禁用" }).isDisabled());
  await checkRow(page.locator("#many"), Array.from({ length: 9 }, (_, i) => String(i)), "固定页签宽度充足");
  assert.deepEqual(errors, []);
} finally {
  await browser?.close();
  await server?.close();
  await rm(cacheDir, { recursive: true, force: true });
}
