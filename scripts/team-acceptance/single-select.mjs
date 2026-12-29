import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { alpha, ordinaryPage, room, settle, tab, taskButton } from "./scenarios.mjs";

// Use the same installed Playwright as the tab checks and the bundled UI with isolated IPC.
process.env.P ??= process.env.PATH.split(delimiter)
  .map(dir => resolve(dir, "..", "playwright")).find(dir => existsSync(join(dir, "index.mjs"))) ?? "playwright";
process.env.TEAM_HERO ??= "src-tauri/icons/32x32.png";
const { chromium, openPage } = await import("./page.mjs");
const dist = resolve(process.argv[2] ?? process.env.TEAM_UI_DIST ?? "dist");
const browser = await chromium.launch(process.platform === "win32" ? { channel: "msedge" } : {});
const errors = [];

async function checkFilter(page, name, choice) {
  const trigger = page.locator('[data-slot="dropdown-menu-trigger"][aria-label="' + name + '"]');
  const items = page.getByRole("menuitemradio");
  async function neutral(state) {
    await settle(page);
    const colors = await trigger.evaluate(button => {
      const style = getComputedStyle(button);
      const sample = document.createElement("span");
      button.append(sample);
      const color = token => {
        sample.style.color = "var(" + token + ")";
        return getComputedStyle(sample).color;
      };
      const result = {
        icon: getComputedStyle(button.querySelector("svg")).color, text: style.color, bg: style.backgroundColor,
        foreground: color("--foreground"), selected: color("--split-pane-item-selected"),
      };
      sample.remove();
      return result;
    });
    console.log(name, state, colors.icon, colors.bg);
    assert.equal(colors.icon, colors.foreground, name + state + "图标应为中性色");
    assert.equal(colors.text, colors.foreground, name + state + "文字应为中性色");
    assert.equal(colors.bg, colors.selected, name + state + "背景应为中性选中色");
  }
  async function checkItems() {
    await items.first().waitFor();
    const rows = await items.evaluateAll(options => options.map(item => {
      const mark = item.querySelector('[data-slot="menu-item-indicator"] svg');
      const rect = item.getBoundingClientRect();
      const style = getComputedStyle(item);
      return {
        checked: item.getAttribute("aria-checked") === "true",
        left: parseFloat(style.paddingLeft), right: parseFloat(style.paddingRight),
        mark: mark?.classList.contains("lucide-check") ?? false,
        inset: mark && rect.right - mark.getBoundingClientRect().right,
        size: mark?.getBoundingClientRect().width,
        visible: mark?.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) ?? false,
      };
    }));
    assert.ok(rows.length > 1);
    assert.equal(rows.filter(r => r.checked).length, 1);
    for (const row of rows) {
      assert.ok(row.left === 8 && row.right === 32 && row.mark === row.checked && row.visible === row.checked &&
        (row.checked ? row.size === 16 && Math.abs(row.inset - 8) <= 1 : row.inset === null),
      name + "须左侧文字、右侧对勾，未选项不显示标记 " + JSON.stringify(row));
    }
  }
  await trigger.hover();
  await settle(page);
  await trigger.click();
  await neutral("展开");
  await checkItems();
  const target = choice ? items.filter({ hasText: choice }) : items.nth(1);
  await target.click();
  await items.first().waitFor({ state: "hidden" });
  await page.mouse.move(1, 1);
  assert.equal(await trigger.getAttribute("aria-pressed"), "true");
  await neutral("已筛选");
  await trigger.focus();
  await page.keyboard.press("Enter");
  await checkItems();
  assert.equal(await target.getAttribute("aria-checked"), "true");
  await page.keyboard.press("Home");
  await page.keyboard.press("Enter");
  await items.first().waitFor({ state: "hidden" });
  assert.equal(await trigger.getAttribute("aria-pressed"), "false");
}

try {
  const { page } = await openPage(browser, { dist }, "app", errors);
  await ordinaryPage(page, "app");
  await tab(page, "群组").click();
  await room(page, alpha).click();
  await taskButton(page).click();
  await page.locator(".team-task-search").waitFor();
  for (const colorScheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme });
    await page.waitForFunction(theme => document.documentElement.dataset.theme === theme, colorScheme);
    await checkFilter(page, "筛选任务", "部分完成");
    await checkFilter(page, "按成员筛选");
  }
  assert.deepEqual(errors, []);
  assert.deepEqual(await page.evaluate(() => window.teamTrace.unknown), []);
  console.log("任务和成员单选筛选检查通过");
} finally {
  await browser.close();
}
