import { existsSync } from "node:fs";
import { readFile, readdir } from "node:fs/promises";
import { alpha, beta, button, layout, ordinaryPage, room, selectors, settle, tab, taskButton } from "./scenarios.mjs";

async function elapsed(page, trigger, kind, text) {
  if (trigger) {
    await page.evaluate(() => {
      window.teamStart = null;
      window.teamReadyFrames = 0;
      document.addEventListener("click", () => { window.teamStart = performance.now(); }, { once: true, capture: true });
    });
    await trigger.click();
  }
  const value = await page.waitForFunction(({ kind, text, mapping, fromClick }) => {
    const first = selector => document.querySelector(selector);
    const hit = element => {
      if (!element || !element.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false;
      const b = element.getBoundingClientRect();
      return !!b.width && !!b.height && element.contains(document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2));
    };
    const ready = () => {
      if (kind === "ordinary") return hit(first(".ai-chat-composer__input")) &&
        first(".ai-chat-main")?.innerText.includes(text);
      if (kind === "list") return hit(first(".team-navigation .team-room-link"));
      if (kind === "tasks") return hit(first(".team-records .team-task, .gRecords .gTask"));
      const editor = first(mapping.input);
      const log = first(mapping.history);
      if (!editor || !hit(editor) || editor.disabled || editor.readOnly || !log) return false;
      return Array.from(log.querySelectorAll("*")).some(node =>
        node.children.length === 0 && node.textContent.includes(text) && hit(node));
    };
    if (document.fonts.status !== "loaded" || !ready()) {
      window.teamReadyFrames = 0;
      return false;
    }
    window.teamReadyFrames = (window.teamReadyFrames ?? 0) + 1;
    if (window.teamReadyFrames < 3) return false;
    const start = fromClick ? window.teamStart : 0;
    if (start == null) throw Error("Missing trigger for " + kind);
    return Math.round((performance.now() - start) * 10) / 10;
  }, { kind, text, mapping: selectors, fromClick: !!trigger }, { timeout: 15000 });
  const duration = await value.jsonValue();
  if (!Number.isFinite(duration) || duration <= 0) throw Error("Invalid measurement for " + kind);
  return duration;
}

export async function sampleProcesses(session) {
  const { processInfo } = await session.send("SystemInfo.getProcessInfo");
  const processes = await Promise.all(processInfo.map(async ({ id, type, cpuTime }) => {
    const base = "/proc/" + id;
    try {
      const [smaps, status, descriptors] = await Promise.all([
        readFile(base + "/smaps_rollup", "utf8"), readFile(base + "/status", "utf8"), readdir(base + "/fd"),
      ]);
      const privateKiB = [...smaps.matchAll(/^Private_(?:Clean|Dirty):\s+(\d+) kB/gm)]
        .reduce((total, line) => total + Number(line[1]), 0);
      return { id, type, cpuTime, privateKiB, fileDescriptors: descriptors.length, threads: Number(status.match(/Threads:\s+(\d+)/)[1]) };
    } catch (error) {
      return { id, type, cpuTime, error: error.code || error.message };
    }
  }));
  const total = field => processes.reduce((sum, row) => sum + row[field], 0);
  return {
    processes, cpuSeconds: total("cpuTime"), privateKiB: total("privateKiB"),
    threads: total("threads"), fileDescriptors: total("fileDescriptors"),
  };
}

export async function measure({ page, cdp }, session, run) {
  const ms = run.milliseconds = {};
  const snapshots = run.resources = {};
  const snapshot = async name => {
    const { metrics } = await cdp.send("Performance.getMetrics");
    const names = ["TaskDuration", "ScriptDuration", "LayoutDuration", "JSHeapUsedSize", "Nodes", "JSEventListeners"];
    snapshots[name] = {
      ...await sampleProcesses(session),
      renderer: Object.fromEntries(metrics.filter(row => names.includes(row.name)).map(row => [row.name, row.value])),
      layout: await layout(page),
    };
  };
  const app = run.side === "app";
  ms.navigation = await elapsed(page, null, app ? "ordinary" : "chat", app ? "首页搜索需求" : "干得不错！");
  await ordinaryPage(page, run.side);
  await snapshot("ordinary");
  ms.groups = await elapsed(page, tab(page, "群组"), "list");
  ms.firstRoomClick = await elapsed(page, room(page, alpha), "chat", "试了两版");
  await snapshot("room");
  ms.switchRoom = await elapsed(page, room(page, beta), "chat", "首页搜索的转化率");
  ms.warmReturn = await elapsed(page, room(page, alpha), "chat", "试了两版");
  ms.tasks = await elapsed(page, taskButton(page), "tasks");
  await snapshot("panel");
  await button(page, /^(关闭任务记录|关闭面板)$/).click();
  await tab(page, "项目").click();
  await page.locator(selectors.companion).waitFor();
  await settle(page);
  await snapshot("returned");
}

export function released(runs) {
  const seen = new Set(runs.flatMap(run => Object.values(run.resources ?? {})
    .flatMap(sample => sample.processes.map(process => process.id))));
  return { observedPids: Array.from(seen), liveAfterClose: Array.from(seen).filter(id => existsSync("/proc/" + id)) };
}

export function distribution(values) {
  const sorted = [...values].sort((left, right) => left - right);
  const middle = sorted.length / 2;
  return {
    raw: values, median: (sorted[Math.ceil(middle) - 1] + sorted[Math.floor(middle)]) / 2,
    min: sorted[0], max: sorted.at(-1),
  };
}
