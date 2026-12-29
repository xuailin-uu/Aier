import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { chromium } from "./page.mjs";

const [, , folder, prior] = process.argv;
assert(folder, "Expected a capture directory, optionally followed by a prior run");
const read = async (dir, name) => JSON.parse(await readFile(join(dir, name + ".json"), "utf8"));
const report = await read(folder, "report");
assert.deepEqual(report.failures, []);
for (const side of ["app", "prototype"]) assert.equal(report.summary[side].valid, 5);

const states = await read(folder, "app-states");
const web = await read(folder, "prototype-states");
function evaluate({ observed, snapshots }) {
  const wide = snapshots["05-tasks"];
  const small = snapshots["06-tasks-1050x585"].elements;
  return {
    adjacentToSidebar: observed.sidebarGapPx >= 0 && observed.sidebarGapPx <= 1,
    singleComposer: observed.ordinaryStillRendered === false,
    noCompanionOverlap: observed.companionOverlapPx === 0,
    firstSplitEqual: observed.widthDifferencePx <= 1,
    fourTabs: wide.tabs.slice(0, 4).join("|") === "群信息|任务记录|文件|记忆",
    wideSplit: wide.elements.list?.centerExposed === true && wide.elements.detail?.centerExposed === true,
    shortWindowComposer: small.input?.centerExposed === true,
    textMenu: observed.textActions.join("|") === "引用|复制",
    pngAccepted: observed.pngRejected === false && snapshots["10-attachment"]?.elements.send?.disabled === false,
    otherRoomDraftEmpty: observed.betaDraftEmpty,
    roomDraftRestored: observed.alphaDraftRestored,
    companionRestored: observed.returnedCompanion,
    followsSystemTheme: snapshots["07-tasks-dark"].theme === "dark" && snapshots["08-group-info"].theme === "light",
  };
}
const observations = { app: evaluate(states), prototype: evaluate(web) };
const failures = Object.entries(observations.app).filter(([, ok]) => !ok).map(([name]) => name);
const frames = Object.keys(web.snapshots);
assert.deepEqual(Object.keys(states.snapshots), frames);
assert.equal(frames.length, 14);
const browser = await chromium.launch({ headless: true });
const differences = {};
try {
  const page = await browser.newPage();
  const png = async (folder, name) => (await readFile(join(folder, name + ".png"))).toString("base64");
  for (const frame of frames) {
    const images = [await png(folder, "app-" + frame), await png(folder, "prototype-" + frame)];
    if (prior) images.push(await png(prior, "app-" + frame));
    differences[frame] = await page.evaluate(async images => {
      const decoded = await Promise.all(images.map(async image => {
        const file = await (await fetch("data:image/png;base64," + image)).blob();
        const bitmap = await createImageBitmap(file);
        const { width, height } = bitmap;
        const context = new OffscreenCanvas(width, height).getContext("2d");
        context.drawImage(bitmap, 0, 0);
        bitmap.close();
        return { width, height, pixels: new Uint32Array(context.getImageData(0, 0, width, height).data.buffer) };
      }));
      const [app, target, previous] = decoded;
      const delta = reference => {
        if (app.width !== reference.width || app.height !== reference.height) throw Error("Viewport mismatch");
        let changed = 0;
        for (let i = 0; i < app.pixels.length; i++) if (app.pixels[i] !== reference.pixels[i]) changed++;
        return changed;
      };
      return { totalPixels: app.pixels.length, vsPrototype: delta(target), vsPriorApp: previous && delta(previous) };
    }, images);
  }
} finally {
  await browser.close();
}
const before = prior && (await read(prior, "report")).summary.app.milliseconds;
const deltaMs = before && Object.fromEntries(Object.entries(report.summary.app.milliseconds).map(([key, values]) =>
  [key, { median: +(values.median - before[key].median).toFixed(1), max: +(values.max - before[key].max).toFixed(1) }]));
console.log(JSON.stringify({ observations, failures, differences, deltaMs }, null, 2));
if (failures.length || !Object.values(observations.prototype).every(Boolean)) process.exitCode = 1;
