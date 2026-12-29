import { strict as assert } from "node:assert";
import { writeFile } from "node:fs/promises";
import { chromium, openPage } from "./page.mjs";
import { alpha, ordinaryPage, room, settle, tab } from "./scenarios.mjs";

const [, , dist, output] = process.argv;
const browser = await chromium.launch({ headless: true });
const results = { loads: [], errors: [] };
const open = async () => {
  const { page } = await openPage(browser, { dist }, "app", results.errors);
  await ordinaryPage(page, "app");
  return page;
};

async function measure() {
  const page = await open();
  await page.evaluate(() => {
    const record = window.groupEntry = {};
    const mark = key => { record[key] ??= performance.now() - record.start; };
    document.querySelector(".team-tabs").addEventListener("click", () => {
      performance.setResourceTimingBufferSize(2000);
      performance.clearResourceTimings();
      record.start = performance.now();
      const observer = new MutationObserver(() => {
        if (document.querySelector(".team-loading")) mark("fallback");
        if (window.teamTrace.subscriptions.length) mark("subscribed");
        const selected = Array.from(document.querySelectorAll(".team-room-link"))
          .find(node => node.innerText.includes("设计研发组"));
        if (selected && selected.getBoundingClientRect().height && !selected.disabled) {
          mark("data");
          observer.disconnect();
          requestAnimationFrame(() => requestAnimationFrame(() => mark("paint")));
        }
      });
      observer.observe(document.body, { childList: true, subtree: true });
    }, { capture: true, once: true });
  });
  await tab(page, "群组").click();
  await room(page, alpha).waitFor();
  await page.waitForFunction(() => window.groupEntry.paint != null);
  const row = await page.evaluate(() => {
    const timing = window.groupEntry;
    const resources = performance.getEntriesByType("resource").filter(item => item.startTime >= timing.start);
    return {
      ...timing,
      assets: resources.length,
      endOfTransfers: Math.max(...resources.map(item => item.responseEnd - timing.start)),
      subscriptions: window.teamTrace.subscriptions.length,
    };
  });
  assert.equal(row.subscriptions, 1);
  assert.ok(row.assets && row.data <= row.paint && row.subscribed <= row.paint);
  results.loads.push(row);
  await page.close();
}

async function switchWhilePending() {
  const page = await open();
  const chunk = /\/TeamSpace-[^/]+\.js$/;
  const release = Promise.withResolvers();
  await page.route(chunk, async route => {
    await release.promise;
    await route.fallback();
  });
  const started = page.waitForRequest(chunk);
  const done = page.waitForResponse(chunk);
  try {
    await tab(page, "群组").click();
    await started;
    await page.locator(".team-loading").waitFor();
    await tab(page, "项目").click();
  } finally {
    release.resolve();
  }
  await (await done).finished();
  await settle(page);
  const inspect = () => page.evaluate(() => ({
    subscriptions: window.teamTrace.subscriptions.length,
    opened: window.teamTrace.counts.subscribe_ai_team ?? 0,
    released: window.teamTrace.counts.unsubscribe_ai_team ?? 0,
    views: document.querySelectorAll(".team-navigation").length,
    sends: window.teamTrace.actions.filter(a => a.kind === "send").length,
  }));
  const late = await inspect();
  assert.deepEqual(late, { subscriptions: 0, opened: 0, released: 0, views: 0, sends: 0 });
  await tab(page, "群组").click();
  await room(page, alpha).waitFor();
  await settle(page);
  const active = await inspect();
  assert.deepEqual(active, { subscriptions: 1, opened: 1, released: 0, views: 1, sends: 0 });
  await tab(page, "项目").click();
  await settle(page);
  const closed = await inspect();
  assert.deepEqual(closed, { subscriptions: 0, opened: 1, released: 1, views: 0, sends: 0 });
  results.switch = { late, active, closed };
  await page.close();
}

try {
  for (let i = 0; i < 5; i++) await measure();
  await switchWhilePending();
  assert.deepEqual(results.errors, []);
  console.log(JSON.stringify({ paint: results.loads.map(row => row.paint), ...results.switch }));
} finally {
  await browser.close();
  await writeFile(output, JSON.stringify(results, null, 2));
}
