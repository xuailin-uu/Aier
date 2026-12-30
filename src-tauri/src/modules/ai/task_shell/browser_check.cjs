"use strict";
const { createHash } = require("node:crypto");
const { port, path, steps, offset = 0, proofs = [], laterRestart } = require("/check/input.json");
const origin = new URL("http://127.0.0.1:" + port);
const local = (url) => new URL(url).origin === origin.origin;
const progress = (state) => process.stdout.write(state + "\n");
const mutates = method => ["POST", "PUT", "PATCH", "DELETE"].includes(method);
const digest = value => createHash("sha256").update(JSON.stringify(value)).digest("hex");

function fields(data) {
  const result = [];
  function visit(value, path, ids, position) {
    if (Array.isArray(value)) {
      value.forEach((row, index) => visit(row, [...path, "[]"], ids, index));
    } else if (value && typeof value === "object") {
      const keys = Object.keys(value);
      const namedIds = keys.filter(k => /(?:Id|ID|_id)$/.test(k));
      const id = keys.find(k => /^(id|_id|uuid)$/i.test(k)) ?? (namedIds.length === 1 ? namedIds[0] : undefined);
      if (id && value[id] !== null) {
        if (!(Number.isSafeInteger(value[id]) || (typeof value[id] === "string" && value[id]))) return;
        path = [...path, [id, value[id]]];
        ids = [...ids, String(value[id])];
      }
      for (const [key, child] of Object.entries(value)) {
        if (key !== id) visit(child, [...path, key], ids, position);
      }
    } else if (value !== null) {
      result.push({ path: digest(path), field: path.at(-1), ids, value, position });
    }
  }
  visit(data, [], []);
  return result;
}

function localFrame(frame) {
  for (let f = frame; f; f = f.parentFrame()) {
    if (f.isDetached() || !local(f.url())) return false;
  }
  return true;
}

async function owner(page, selector) {
  if (page.frames().length === 1) return page.mainFrame();
  const elements = await page.locator(selector).elementHandles();
  try {
    if (elements.length === 1) return await elements[0].ownerFrame();
  } finally {
    await Promise.all(elements.map(element => element.dispose()));
  }
}

function visibleView(nodes) {
  if (nodes.length !== 1) return;
  const [node] = nodes;
  const ids = [];
  for (let p = node; p; p = p.parentElement) {
    for (const attr of p.attributes) {
      if (/^data-(?:.+-)?id$/.test(attr.name)) ids.unshift(attr.value);
    }
  }
  return { ids, attributes: Object.entries(node.dataset), text: node.innerText, id: node.id };
}

function matches(row, view, value) {
  if (view.ids.some((id, i) => row.ids[i] !== id)) return false;
  if (String(row.value) === value) return true;
  if (view.id === row.field && ["status", "state"].includes(row.field) &&
      !view.attributes.some(([key]) => ["status", "state"].includes(key))) return true;
  return view.attributes.some(([key, raw]) => raw === String(row.value) &&
    (key === row.field || (["status", "state"].includes(key) && ["status", "state"].includes(row.field))));
}

const untriggeredStep = 0;
function observe(page) {
  const writes = new Map(), readbacks = [], changed = new Set();
  const lastReload = steps.findLastIndex(s => s.action === "reload") + offset + 1;
  const repeated = new Set();
  let sawReload = false;
  for (const step of steps) {
    if (step.action === "reload") sawReload = true;
    if (sawReload && step.action === "expectText") repeated.add(JSON.stringify([step.selector, step.value]));
  }
  const requests = new WeakMap(), pending = new Set();
  let frames = new WeakMap();
  let navigation = offset, trigger, current = offset;
  function snapshot(frame) {
    if (!frames.has(frame)) frames.set(frame, { records: new Map(), changes: [] });
    return frames.get(frame);
  }
  page.on("request", request => {
    if (!local(request.url()) || !["fetch", "xhr", "document"].includes(request.resourceType())) return;
    try {
      const frame = request.frame();
      if (localFrame(frame)) requests.set(request, { frame, navigation, trigger });
    } catch { }
  });
  page.on("response", response => {
    const request = response.request(), source = requests.get(request);
    const method = request.method();
    if (!source || !mutates(method)) return;
    const step = source.trigger?.step ?? untriggeredStep;
    if (!writes.has(step) || response.ok()) {
      writes.set(step, { step, method, status: response.status(), observedAt: current });
    }
  });

  async function collect(request, source) {
    const response = await request.response();
    if (!response?.ok() || !/json/i.test(response.headers()["content-type"] ?? "")) return;
    const rows = fields(await response.json());
    if (source.navigation !== navigation) return;
    const state = snapshot(source.frame);
    const url = new URL(request.url());
    const segments = url.pathname.split("/");
    const write = source.trigger?.frame === source.frame && mutates(request.method()) && source.trigger;
    const changes = [];
    for (const row of rows) {
      const id = segments.indexOf(row.ids[0]);
      const resource = id < 0 ? url.pathname : segments.slice(0, id).join("/");
      const key = row.ids.length ? digest([resource, row.path]) : digest([url.href, row.path, row.position]);
      const old = state.records.get(key);
      const fingerprint = digest([key, row.value, row.position]);
      if (write && old?.fingerprint !== fingerprint && (old || response.status() === 201 || row.position !== undefined)) {
        changes.push({ ...row, fingerprint });
      }
      state.records.set(key, { ...row, navigation, fingerprint, get: request.method() === "GET", status: response.status() });
    }
    if (write) {
      state.changes = changes;
      state.write = write.step;
    }
  }
  page.on("requestfinished", request => {
    const source = requests.get(request);
    if (!source || source.navigation !== navigation || !(request.method() === "GET" || mutates(request.method()))) return;
    const reading = collect(request, source).catch(() => {}).finally(() => pending.delete(reading));
    pending.add(reading);
  });

  return {
    async before(step, index) {
      current = index;
      if (step.action === "reload") {
        navigation = index;
        trigger = undefined;
        frames = new WeakMap();
        return;
      }
      if (["visible", "expectText"].includes(step.action)) return;
      let needsFrame = false;
      // A fixed fixture may already show the expected text before the click.
      for (let i = index - offset; i < steps.length; i++) {
        const next = steps[i];
        if (next.action === "visible") continue;
        if (next.action !== "expectText") break;
        const before = await page.locator(next.selector).allInnerTexts();
        if (!before.some(text => text.includes(next.value))) {
          changed.add(offset + i + 1);
          needsFrame ||= laterRestart || (index < lastReload && repeated.has(JSON.stringify([next.selector, next.value])));
        }
      }
      const frame = needsFrame ? await owner(page, step.selector) : undefined;
      trigger = { step: index, frame };
    },
    async after(step, view) {
      if (step.action !== "expectText") return;
      const mayChange = trigger?.frame && changed.has(current) && writes.has(trigger?.step);
      const assertion = digest([step.selector, step.value]);
      if (!mayChange && !proofs.some(p => p.assertion === assertion && p.change < navigation)) return;
      const frame = await owner(page, step.selector);
      await Promise.all(pending);
      if (!frame || !localFrame(frame)) return;
      const state = snapshot(frame);
      const marker = digest([frame.url(), frame.name(), assertion, view.ids]);
      if (mayChange && trigger?.frame === frame && state.write === trigger.step) {
        const candidates = state.changes.filter(row => matches(row, view, step.value));
        if (candidates.length === 1) {
          proofs.push({ marker, assertion, write: state.write, change: current, fingerprint: candidates[0].fingerprint });
        }
      }
      if (!navigation) return;
      for (let i = proofs.length - 1; i >= 0; i--) {
        const proof = proofs[i];
        if (proof.marker !== marker || proof.change >= navigation) continue;
        for (const row of state.records.values()) {
          if (row.get && row.navigation === navigation && row.fingerprint === proof.fingerprint && matches(row, view, step.value)) {
            readbacks.push({ navigation, assertion: current, status: row.status, write: proof.write, change: proof.change });
            return;
          }
        }
      }
    },
    result: () => ({ writes: [...writes.values()], readbacks, changed: [...changed], proofs }),
  };
}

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
      let view = await element.evaluateAll(visibleView);
      if (!view?.text.includes(step.value)) {
        progress("mismatch");
        do {
          await page.waitForTimeout(50);
          view = await element.isVisible() && await element.evaluateAll(visibleView);
        } while (!view || !view.text.includes(step.value));
      }
      return view;
    }
    default: throw new Error("unknown step");
  }
}

async function check() {
  let browser;
  let stepsCompleted = Math.max(0, offset - 1);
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
    const network = observe(page);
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
    if (offset) {
      stepsCompleted++;
      progress("step");
    }
    for (const step of steps) {
      if (foreign) throw new Error("navigation");
      await network.before(step, stepsCompleted + 1);
      const view = await perform(page, step);
      await network.after(step, view);
      if (foreign) throw new Error("navigation");
      stepsCompleted++;
      progress("step");
    }
    if (foreign || !local(page.url())) throw new Error("navigation");
    progress("capture");
    status = "result_failed";
    const observations = network.result();
    const title = offset || observations.writes.length ? "" : await page.title();
    const screenshot = (await page.screenshot({ type: "png" })).toString("base64");
    if (foreign || !local(page.url())) throw new Error("navigation");
    return { status: "passed", browserVersion, title, stepsCompleted, screenshot, ...observations,
      message: "已在隔离的本地服务上完成页面检查并截取视口。" };
  } catch {
    if (browser && !browser.isConnected()) status = "browser_failed";
    const message = status === "browser_failed" ? "无头 Chromium 启动失败或意外退出，请检查浏览器及系统库。"
      : status === "result_failed" ? "未能取得页面标题和截图。"
      : stepsCompleted < offset + steps.length ? "页面加载或第 " + (stepsCompleted + 1) + " 步操作失败，请检查路径和元素。"
      : "页面加载或本地地址核验失败。";
    return { status, stepsCompleted, message };
  } finally {
    if (browser) await browser.close();
  }
}

check().then(result => progress(JSON.stringify(result)), () => process.exitCode = 1);
