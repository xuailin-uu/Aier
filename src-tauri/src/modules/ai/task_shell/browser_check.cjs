"use strict";
const { port, path, steps } = require("/check/input.json");
const origin = new URL("http://127.0.0.1:" + port);
const local = (url) => new URL(url).origin === origin.origin;
const progress = (state) => process.stdout.write(state + "\n");

async function perform(page, step) {
  if (step.action === "reload") {
    if (!(await page.reload())?.ok()) throw new Error("reload");
    return;
  }
  const element = page.locator(step.selector);
  switch (step.action) {
    case "visible": await element.waitFor({ state: "visible" }); break;
    case "click": await element.click(); break;
    case "fill": await element.fill(step.value); break;
    case "press": await element.press(step.value); break;
    case "select": await element.selectOption({ value: step.value }); break;
    case "check": await element.check(); break;
    case "uncheck": await element.uncheck(); break;
    case "expectText": {
      await element.waitFor({ state: "visible" });
      if (!(await element.innerText()).includes(step.value)) {
        progress("mismatch");
        do {
          await page.waitForTimeout(50);
        } while (!(await element.isVisible()) || !(await element.innerText()).includes(step.value));
      }
      break;
    }
    default: throw new Error("unknown step");
  }
}

async function check() {
  let browser;
  let stepsCompleted = 0;
  let status = "browser_failed";
  try {
    browser = await require("/opt/playwright-core").chromium.launch({
      headless: true, executablePath: "/opt/chromium/chrome-headless-shell",
      chromiumSandbox: true, timeout: 0,
    });
    const browserVersion = browser.version();
    const context = await browser.newContext({
      acceptDownloads: false, serviceWorkers: "block", viewport: { width: 1280, height: 720 },
    });
    context.setDefaultTimeout(0);
    await context.route("**/*", route => local(route.request().url()) ? route.continue() : route.abort());
    await context.routeWebSocket("**/*", socket => {
      if (new URL(socket.url()).origin === "ws://" + origin.host) socket.connectToServer();
      else void socket.close();
    });
    const page = await context.newPage();
    let foreign = false;
    page.on("framenavigated", frame => {
      if (frame === page.mainFrame() && !local(frame.url())) foreign = true;
    });
    progress("page");
    status = "page_failed";
    const response = await page.goto(new URL(path, origin).href);
    if (!response?.ok()) {
      return { status, stepsCompleted, message: "页面未正常加载，HTTP " + (response?.status() ?? "无响应") + "。" };
    }
    for (const step of steps) {
      if (foreign) throw new Error("navigation");
      await perform(page, step);
      if (foreign) throw new Error("navigation");
      stepsCompleted++;
      progress("step");
    }
    if (foreign || !local(page.url())) throw new Error("navigation");
    progress("capture");
    status = "result_failed";
    const title = await page.title();
    const screenshot = (await page.screenshot({ type: "png" })).toString("base64");
    if (foreign || !local(page.url())) throw new Error("navigation");
    return { status: "passed", browserVersion, title, stepsCompleted, screenshot,
      message: "已在隔离的本地服务上完成页面检查并截取视口。" };
  } catch {
    if (browser && !browser.isConnected()) status = "browser_failed";
    const message = status === "browser_failed" ? "无头 Chromium 启动失败或意外退出，请检查浏览器及系统库。"
      : status === "result_failed" ? "未能取得页面标题和截图。"
      : stepsCompleted < steps.length ? "页面加载或第 " + (stepsCompleted + 1) + " 步操作失败，请检查路径和元素。"
      : "页面加载或本地地址核验失败。";
    return { status, stepsCompleted, message };
  } finally {
    if (browser) await browser.close();
  }
}

check().then(result => progress(JSON.stringify(result)), () => process.exitCode = 1);
