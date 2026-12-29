import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile, mkdir, writeFile } from "node:fs/promises";
import { cpus, loadavg, release } from "node:os";
import { join, resolve } from "node:path";
import { team } from "./fixture.mjs";
import { distribution, measure, released } from "./measure.mjs";
import { chromium, openPage } from "./page.mjs";
import { capture } from "./scenarios.mjs";

const [, , dist, prototype, output, revision] = process.argv;
assert(dist && prototype && output && revision, "Expected desktop build, Team.html, new output directory, and source revision");
const files = { dist: resolve(dist), prototype: resolve(prototype) };
const hash = async path => createHash("sha256").update(await readFile(path)).digest("hex");
const prototypeHash = await hash(files.prototype);
assert.equal(prototypeHash, "0ac841965af911b6eab097f7a00432c7917bfa0cb65ae13fd3fc4d11ab0a44e8", "Recheck the changed prototype against the documented source first");
const write = (name, item) => writeFile(join(output, name + ".json"), JSON.stringify(item, null, 2) + "\n", { flag: "wx" });
await mkdir(output);
const environment = {
  files, revision, prototypeHash, started: new Date().toISOString(), kernel: release(), node: process.version,
  cpu: cpus()[0].model, cores: cpus().length, loadBefore: loadavg(), fontConfig: process.env.FONTCONFIG_FILE,
  desktopManifest: await hash(join(files.dist, ".vite/manifest.json")), lockfile: await hash("pnpm-lock.yaml"),
  scripts: Object.fromEntries(await Promise.all(["fixture", "page", "measure", "scenarios", "run"].map(async name =>
    [name, await hash(new URL(name + ".mjs", import.meta.url))]))),
};
await write("team", team);
const runs = [];
const sides = ["app", "prototype"];
async function exercise(side, index) {
  const run = { side, index, load: loadavg(), errors: [] };
  const browser = await chromium.launch({ headless: true });
  environment.chromium = browser.version();
  let info;
  try {
    const session = await browser.newBrowserCDPSession();
    info = await openPage(browser, files, side, run.errors);
    if (index) await measure(info, session, run);
    else await capture(info.page, side, output, run);
    if (side === "app") {
      run.ipc = await info.page.evaluate(() => window.teamTrace);
      if (run.ipc.unknown.length) run.errors.push("Unknown commands " + run.ipc.unknown.join(", "));
      if (run.ipc.subscriptions.length) run.errors.push("Team subscription survived return to project");
      if (run.ipc.performance.some(sample => !sample.succeeded)) run.errors.push("Application performance event failed");
    }
  } catch (error) {
    run.errors.push(error.stack ?? error.message);
    if (info) await info.page.screenshot({ path: join(output, side + "-failure-" + index + ".png") }).catch(() => {});
  } finally {
    await browser.close();
    run.processCleanup = released([run]);
    if (run.processCleanup.liveAfterClose.length) run.errors.push("Browser process still present");
    for (const sample of Object.values(run.resources ?? {})) {
      if (sample.processes.some(row => row.error)) run.errors.push("Process counters unavailable");
    }
    await write(side + "-" + (index || "states"), run);
    console.log(side, index || "states", run.errors.length ? run.errors : run.milliseconds ?? run.observed);
  }
  return run;
}

for (let i = 1; i <= 5; i++) {
  for (const side of i % 2 ? sides : [...sides].reverse()) runs.push(await exercise(side, i));
}
const states = {};
for (const side of sides) states[side] = await exercise(side, 0);
const summary = {};
for (const side of sides) {
  const successes = runs.filter(row => row.side === side && !row.errors.length);
  summary[side] = {
    valid: successes.length,
    milliseconds: Object.fromEntries(Object.keys(successes[0]?.milliseconds ?? {}).map(name =>
      [name, distribution(successes.map(row => row.milliseconds[name]))])),
    byState: Object.fromEntries(Object.keys(successes[0]?.resources ?? {}).map(name =>
      [name, Object.fromEntries(["privateKiB", "threads", "fileDescriptors", "cpuSeconds"].map(field =>
        [field, distribution(successes.map(row => row.resources[name][field]))]))])),
    observations: states[side].observed,
  };
}
const failures = [...runs, ...Object.values(states)].filter(run => run.errors.length)
  .map(({ side, index, errors }) => ({ side, index, errors }));
await write("report", { environment: { ...environment, loadAfter: loadavg(), ended: new Date().toISOString() }, summary, failures });
if (failures.length) process.exitCode = 1;
