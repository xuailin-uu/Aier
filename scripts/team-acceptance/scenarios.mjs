import { join } from "node:path";
import { writeFile } from "node:fs/promises";

export const selectors = {
  sidebar: ".ai-chat-sidebar",
  ordinary: ".ai-chat-composer",
  companion: ".ai-chat-companion, .gProject > div:nth-child(2)",
  chat: ".team-chat, .gChat",
  history: ".team-history[role=log], .gHistory",
  input: ".team-composer textarea, .gCompose textarea",
  send: ".team-send, .gCompose button.send",
  panel: ".team-room-side, .gRight",
  list: ".team-records, .gRecords",
  detail: ".team-record, .gExecution",
  menu: "[role=menu]",
};
export const alpha = "设计研发组";
export const beta = "数据分析组";
export const room = (page, name) => page.locator(".team-navigation").getByText(name, { exact: true });
export const tab = (page, name) => page.locator(".team-tabs").getByText(name, { exact: true });
export const button = (page, name) => page.getByRole("button", { name, exact: true }).first();
export const taskButton = page => button(page, /^(任务记录|展开任务面板)$/);
export const settle = page => page.evaluate(async () => {
  await document.fonts.ready;
  await new Promise(requestAnimationFrame);
  await Promise.allSettled(document.getAnimations().filter(animation =>
    animation.effect?.getComputedTiming().iterations !== Infinity).map(animation => animation.finished));
  await new Promise(requestAnimationFrame);
});

export async function ordinaryPage(page, side) {
  if (side === "prototype") {
    await tab(page, "项目").click();
    if (await button(page, "展开 Agent 侧栏").isVisible()) await button(page, "展开 Agent 侧栏").click();
  } else {
    await page.locator(".ai-chat-main").getByText("首页搜索需求", { exact: true }).first().waitFor();
    await button(page, "展开侧边栏").click();
  }
  await page.locator(selectors.companion).waitFor();
  await settle(page);
}

export async function layout(page) {
  return page.evaluate(mapping => {
    const elements = {};
    for (const [key, selector] of Object.entries(mapping)) {
      const node = document.querySelector(selector);
      if (!node || !node.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) continue;
      const { x, y, width, height } = node.getBoundingClientRect();
      if (!width || !height) continue;
      const target = document.elementFromPoint(x + width / 2, y + height / 2);
      elements[key] = { x, y, width, height, centerExposed: node.contains(target),
        overflowX: node.scrollWidth - node.clientWidth, disabled: node.matches(":disabled") };
    }
    return {
      viewport: [innerWidth, innerHeight], theme: document.documentElement.dataset.theme,
      visibilityState: document.visibilityState, elements,
      subscriptions: window.teamTrace?.subscriptions.length,
      times: Array.from(document.querySelectorAll(mapping.history.split(", ").map(s => s + " time").join(",")), t => t.innerText),
      tabs: Array.from(document.querySelectorAll(".team-stage [role=tab],.gRight [role=tab]"), t => t.innerText),
    };
  }, selectors);
}

export async function capture(page, side, folder, result) {
  const app = side === "app";
  const snapshots = result.snapshots = {};
  const observed = result.observed = {};
  const input = page.locator(selectors.input);
  const snap = async name => {
    await page.mouse.move(0, 0);
    await settle(page);
    snapshots[name] = await layout(page);
    await page.screenshot({ path: join(folder, side + "-" + name + ".png"), animations: "disabled" });
  };
  await ordinaryPage(page, side);
  await snap("01-ordinary");
  await tab(page, "群组").click();
  await room(page, alpha).click();
  await input.waitFor();
  const praise = page.locator(selectors.history).getByText("干得不错！", { exact: true });
  await praise.waitFor();
  await snap("02-room-m5");
  const { sidebar, chat, companion, ordinary } = snapshots["02-room-m5"].elements;
  observed.sidebarGapPx = chat.x - sidebar.x - sidebar.width;
  observed.ordinaryStillRendered = !!ordinary;
  observed.companionOverlapPx = companion ? Math.max(0, Math.min(chat.x + chat.width, companion.x + companion.width)
    - Math.max(chat.x, companion.x)) : 0;

  await praise.click({ button: "right" });
  await snap("03-context-m5");
  observed.textActions = await page.getByRole("menuitem").allTextContents();
  await page.keyboard.press("Escape");
  await button(page, /^(指定成员|提及成员)$/).click();
  await snap("04-mention");
  await page.keyboard.press("Escape");
  await input.click();

  await taskButton(page).click();
  await page.locator(selectors.list).waitFor();
  if (side === "app") {
    await page.getByText("正在读取执行记录…", { exact:true }).first().waitFor({ state:"hidden" });
    if (process.env.TEAM_RICH_DEMO) {
      const tool = page.locator(".team-execution .ai-chat-agent-tool__trigger").first();
      await tool.waitFor();
      if (await tool.getAttribute("aria-expanded") !== "true") await tool.click();
      await page.locator(".team-evidence-value").first().waitFor();
    }
  }
  await snap("05-tasks");
  const panes = snapshots["05-tasks"].elements;
  observed.widthDifferencePx = Math.abs(panes.chat.width - panes.panel.width);
  observed.praiseInTaskList = (await page.locator(selectors.list).innerText()).includes("干得不错！");
  for (const [width, height] of [[1050, 900], [1050, 585]]) {
    await page.setViewportSize({ width, height });
    await snap("06-tasks-" + width + "x" + height);
  }
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForFunction(() => document.documentElement.dataset.theme === "dark");
  await snap("07-tasks-dark");
  await page.emulateMedia({ colorScheme: "light" });
  await button(page, /^(关闭任务记录|关闭面板)$/).click();
  await button(page, /^(群信息|群组设置)$/).click();
  await snap("08-group-info");
  const close = async () => {
    if (await page.getByRole("dialog").count()) await page.keyboard.press("Escape");
    else await button(page, "关闭面板").click();
    await settle(page);
  };
  await close();

  const draft = "保留这条未发送的群组草稿";
  await input.fill(draft);
  await room(page, beta).click();
  await snap("09-room-beta");
  observed.betaDraftEmpty = await input.inputValue() === "";
  await room(page, alpha).click();
  observed.alphaDraftRestored = await input.inputValue() === draft;
  await input.fill("");

  const file = page.locator(".team-composer input[type=file],.gCompose input[type=file]").first();
  if (await file.count()) {
    await file.setInputFiles({ name: "sample.png", mimeType: "image/png", buffer: Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64") });
    await page.getByText(/读取附件失败|sample\.png/).first().waitFor();
    observed.pngRejected = await page.getByText(/读取附件失败/).count() > 0;
    await snap("10-attachment");
  }
  await tab(page, "项目").click();
  await snap("11-return");
  observed.returnedCompanion = !!snapshots["11-return"].elements.companion;
  await button(page, "智能体团队").click();
  await page.getByText(/新建智能体/).first().waitFor();
  await snap("12-members");
  await page.getByText(/新建智能体/).first().click();
  await snap("13-member-editor");
  await close();

  if (app) {
    if (await button(page, "关闭团队管理").isVisible()) await button(page, "关闭团队管理").click();
    await room(page, alpha).click();
    await input.fill("干得不错！");
    await input.press("Enter");
    await room(page, beta).click();
    await page.locator(".team-bubble").filter({hasText:"想采用哪种"}).click({ button:"right" });
    await page.getByRole("menuitem",{name:"引用",exact:true}).click();
    await input.fill("你看着办");
    await input.press("Enter");
    await tab(page, "项目").click();
    await settle(page);
    await writeFile(join(folder, "ipc.json"), JSON.stringify(await page.evaluate(() => window.teamTrace), null, 2));
  }
}
