import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import test from "node:test";
import { basicCatalog } from "@a2ui/web_core/catalogs/basic/v1";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const fixture = JSON.parse(readFileSync(new URL("../../test/fixtures/agent-ui/catalog.json", import.meta.url), "utf8"));

test("the main Agent validates and publishes every Basic Catalog component through the host request", async t => {
  const server = await provider((_request, index) => sse("chatCompletions", index === 1 ? {
    calls: [{ id: "basic-catalog", name: "render_ui", args: fixture }],
  } : { text: "已展示示例交互界面。" }));
  t.after(() => server.close());
  const result = await runSidecar(config(server.url, {
    session: { task: randomUUID(), thread: randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type !== "storage") return;
    const value = event.request.op === "admit" ? 1
      : event.request.op === "publishSurface" ? { surfaceId: "view-test" }
      : null;
    write({ storageResult: { id: event.id, value } });
  } });
  const surface = result.frames.find(frame => frame.request?.op === "publishSurface")?.request.surface;
  assert.ok(surface, result.frames.find(frame => frame.call?.status === "failed")?.call.output);
  assert.equal(surface.version, "1.0");
  assert.equal(surface.createSurface.catalogId, basicCatalog.id);
  assert.deepEqual(new Set(surface.createSurface.components.map(component => component.component)), new Set(basicCatalog.components.keys()));
  assert.deepEqual(surface.createSurface.dataModel, fixture.dataModel);
  assert.equal(result.frames.at(-1).type, "done");
});
