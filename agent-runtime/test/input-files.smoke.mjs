import assert from "node:assert/strict";
import test from "node:test";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { once } from "node:events";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

for (const format of ["responses", "chatCompletions"]) {
  test(format + " restores chunked user files only on the outgoing request", async t => {
    const server = await provider(() => sse(format, { text: "ok" }));
    t.after(() => server.close());
    const chunk = Buffer.from("%PDF-1.7 private-attachment-wire-test").toString("base64");
    const attachment = createHash("sha256").update(chunk).digest("hex");
    const ref = "desktop-attachment-" + attachment + "-" + chunk.length;
    const file = { filename: "文档.pdf", file_data: "data:application/pdf;base64," + ref };
    const content = [{ type: "text", text: "Read " + ref }, format === "responses"
      ? { type: "input_file", ...file } : { type: "file", file },
      { type: "image_url", image_url: { url: "data:image/png;base64," + ref } }];
    const payload = config(server.url, { format, supportsVision: true, traceContents: true,
      messages: [{ role: "user", content }] });
    const result = await runSidecar(payload, {frame(event, { write }) {
      if (event.type === "inputChunk") {
        assert.equal(event.key, attachment);
        write({storageResult: { id: event.id, value: chunk.slice(event.offset, event.offset + 8) }});
      }
    }});
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.slice(-4)));
    const body = server.requests[0].body;
    const blocks = (body.input ?? body.messages).find(item => item.role === "user").content;
    assert.equal(blocks[0].text, "Read " + ref);
    assert.equal((blocks[1].file ?? blocks[1]).file_data, "data:application/pdf;base64," + chunk);
    assert.equal((blocks[1].file ?? blocks[1]).filename, file.filename);
    assert.equal(blocks[2].image_url.url ?? blocks[2].image_url, "data:image/png;base64," + chunk);
    assert.ok(!JSON.stringify(result.frames).includes(chunk));
  });
}

test("a 49 MiB file bypasses neither the pipe frame budget nor the model input", async t => {
  const length = 4 * Math.ceil(49 * 1024 * 1024 / 3);
  const key = "a".repeat(64);
  const server = createServer(async (req, res) => {
    let count = 0;
    for await (const part of req) count += part.length;
    res.writeHead(count > length && Number(req.headers["content-length"]) === count ? 200 : 400,
      { "content-type": "text/event-stream", connection: "close" });
    res.end(sse("responses", { text: "delivered" }).data);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(async () => {
    const done = once(server, "close");
    server.close();
    server.closeAllConnections();
    await done;
  });
  const payload = config("http://127.0.0.1:" + server.address().port, {
    format: "responses", messages: [{role:"user",content:[{type:"input_file",filename:"data.csv",
      file_data:"data:text/csv;base64,desktop-attachment-" + key + "-" + length}]}],
  });
  let supplied = 0;
  const result = await runSidecar(payload, {frame(event, {write}) {
    if (event.type !== "inputChunk") return;
    assert.equal(event.offset, supplied);
    const size = Math.min(length - supplied, 1024 * 1024);
    supplied += size;
    write({storageResult:{ id:event.id, value:"YQok".repeat(size/4) }});
  }});
  assert.equal(supplied, length);
  assert.equal(result.text, "delivered");
});
