// Isolated filesystem probe. Bypass the settings validator only in this experiment.
// Run with the test modules emitted by the runtime test build.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { open, readdir } from "node:fs/promises";
import { toolSlots } from "../dist/test-modules/context-reader.js";
import { runtimeDefaults } from "../dist/test-modules/protocol.js";

const root = new URL("../../src-tauri/src/modules/", import.meta.url);
const files = (await readdir(root, { recursive: true, withFileTypes: true }))
  .filter(file => file.isFile() && file.name.endsWith(".rs"))
  .map(file => file.parentPath + "/" + file.name).sort().slice(0, 100);
assert.equal(files.length, 100);

let expected;
for (const [index, order] of [[1, 2, 4], [2, 4, 1], [4, 1, 2]].entries()) {
  for (const width of order) {
    const admit = toolSlots({ ...runtimeDefaults, MAX_PARALLEL_READS: width });
    let active = 0, handles = 0, peak = 0, opened = 0, bytes = 0;
    const initial = process.memoryUsage.rss();
    let rss = initial;
    const start = performance.now();
    const digests = await Promise.all(files.map(async path => {
      const slot = admit("read");
      await slot.previous;
      peak = Math.max(peak, ++active);
      try {
        const handle = await open(path, "r");
        opened = Math.max(opened, ++handles);
        try {
          const data = await handle.readFile();
          bytes += data.length;
          rss = Math.max(rss, process.memoryUsage.rss());
          return createHash("sha256").update(data).digest("hex");
        } finally {
          await handle.close();
          handles--;
        }
      } finally {
        active--;
        slot.release();
      }
    }));
    const ms = +(performance.now() - start).toFixed(2);
    expected ??= digests;
    assert.deepEqual(digests, expected);
    assert.equal(peak, width);
    assert.equal(active, 0);
    assert.equal(handles, 0);
    console.log(JSON.stringify({ platform: process.platform, node: process.version,
      round: index + 1, width, files: files.length, bytes, ms, peak, opened,
      openAtEnd: handles, activeAtEnd: active, rssAtStart: initial, rssPeakSample: rss,
      digest: createHash("sha256").update(digests.join("")).digest("hex") }));
  }
}
