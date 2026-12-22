import assert from "node:assert/strict";
import test from "node:test";
import { ModelStream } from "../dist/test-modules/model.js";
import { FrameReader, RunControl, writeFrame, runtimeParameters, runtimeDefaults } from "../dist/test-modules/protocol.js";
import catalog from "../src/runtime-parameters.json" with { type: "json" };

test("storage frames can exceed the former lifetime cap and still deliver done", async () => {
  let total = 0;
  let last;
  const sink = async line => {
    total += Buffer.byteLength(line);
    last = JSON.parse(line).type;
  };
  const data = "x".repeat(1024 * 1024);
  for (let i = 0; i < 70; i++) await writeFrame({ type: "storage", request: { op: "put", data } }, sink);
  await writeFrame({ type: "done" }, sink);
  assert.ok(total > 64 * 1024 * 1024);
  assert.equal(last, "done");
});

test("a UTF-8 frame above 64 MiB survives both directions and a following frame", async () => {
  const reader = new FrameReader();
  const length = 64 * 1024 * 1024 + 1;
  const received = [];
  const sink = async line => {
    const data = Buffer.from(line);
    for (let i = 0; i < data.length; i += 65537) {
      reader.feed(data.subarray(i, i + 65537), value => received.push(value.data?.length ?? value.type));
    }
  };
  await writeFrame({ type: "storage", data: "a".repeat(length) }, sink);
  await writeFrame({ type: "done" }, sink);
  assert.deepEqual(received, [length, "done"]);
});

test("visible, child and summary streams cross former 2 and 8 MiB boundaries without losing replay evidence", async () => {
  for (const visible of [true, false]) {
    const stream = new ModelStream(new RunControl(async () => {}), undefined, false, visible);
    stream.beginAttempt(1);
    for (const size of [2 * 1024 * 1024, 1, 6 * 1024 * 1024]) {
      await stream.handleLLMNewToken("x".repeat(size));
    }
    const before = stream.receivedBytes;
    assert.ok(before > 8 * 1024 * 1024);
    assert.equal(stream.textBytes, 8 * 1024 * 1024 + 1);
    stream.beginAttempt(2);
    await stream.handleLLMNewToken("b");
    assert.ok(stream.receivedBytes > before);
    if (visible) {
      await stream.restoreVisibleText("z".repeat(2 * 1024 * 1024 + 1));
      assert.equal(stream.textBytes, 2 * 1024 * 1024 + 1);
    }
  }
});

test("checkpoint compression round trips data beyond the old inflated size limit", async () => {
  const { DesktopCheckpointer } = await import("../dist/test-modules/checkpoints.js");
  const saver = new DesktopCheckpointer("test", new RunControl(async () => {}));
  const value = "z".repeat(64 * 1024 * 1024 + 1);
  const packed = await saver.pack(value);
  assert.equal(await saver.unpack(packed), value);
});

test("the MCP input accepts a directory above 186 tools", async () => {
  const { configuration } = await import("../dist/test-modules/protocol.js");
  const { config, toolDef } = await import("./fixture.mjs");
  const mcpTools = Array.from({length:186}, (_,i) => toolDef("mcp__tool" + i));
  const input = config("http://127.0.0.1:1234", { mcpTools });
  assert.equal(configuration.parse(input).mcpTools.length, 186);
  assert.equal(configuration.parse({ ...input, mcpTools: [...mcpTools, toolDef("mcp__last")] }).mcpTools.length, 187);
});

test("all runtime parameters preserve defaults, explicit endpoints including zero and reject outliers", () => {
  for (const [key, spec] of Object.entries(catalog)) {
    assert.equal(runtimeDefaults[key], spec.default ?? undefined, key);
    for (const value of [spec.min, spec.max]) {
      const settings = { STANDARD_TASK_CHARS: 1, ADVANCED_TASK_CHARS: 6000, [key]: value };
      assert.equal(runtimeParameters.parse(settings)[key], value, key);
    }
    for (const value of [spec.min - 1, spec.max + 1]) {
      assert.equal(runtimeParameters.safeParse({ [key]: value }).success, false, key);
    }
  }
});

test("stream progress renews idle waiting, silence still times out and cancellation remains immediate", async () => {
  const { retryModelRequest } = await import("../dist/test-modules/network-retry.js");
  const { setTimeout: delay } = await import("node:timers/promises");
  const control = new RunControl(async () => {});
  const stream = new ModelStream(control, undefined);
  const request = callback => retryModelRequest(control, stream, 300, callback, async () => {});
  assert.equal(await request(async () => {
    for(let i=0; i<5; i++) {
      await delay(90);
      await stream.handleLLMNewToken("data");
    }
    return "done";
  }), "done");
  assert.equal(stream.onStreamProgress, undefined);
  await assert.rejects(request(() => delay(400)), {code:"ai.agent_model_timeout"});
  await assert.rejects(request(async () => {
    control.stop(new Error("cancelled"));
    stream.requestSignal.throwIfAborted();
  }), /cancelled/);
});

test("checkpoint deltas restore from one verified base after restart and reject missing or changed bases", async () => {
  const { DesktopCheckpointer } = await import("../dist/test-modules/checkpoints.js");
  const { randomBytes } = await import("node:crypto");
  const records = new Map();
  const reads = [];
  const control = {storage: async request => {
    if(request.op === "put") records.set(request.id,{...request,parent:request.parent ?? null,writes:[]});
    else {
      reads.push(request.id);
      return records.get(request.id) ?? null;
    }
  }};
  const start = { configurable: {thread_id:"thread",checkpoint_ns:""} };
  const saver = new DesktopCheckpointer("thread",control);
  const data = randomBytes(100000).toString("base64");
  const make = (id, content) => ({v:4,id,channel_values:{messages:[content,id]},channel_versions:{},versions_seen:{}});
  const a = await saver.put(start,make("a",data),{step:1});
  const b = await saver.put(a,make("b",data),{step:2});
  const c = await saver.put(b,make("c",data),{step:3});
  assert.ok(records.get("c").data[1].length < records.get("a").data[1].length / 2);
  const reader = new DesktopCheckpointer("thread",control);
  assert.deepEqual((await reader.getTuple(c)).checkpoint,make("c",data));
  assert.deepEqual(reads,["c","a"]);
  await saver.put(c,make("d","changed"+data),{step:4});
  assert.ok(!records.get("d").data[0].includes("delta"));
  records.get("a").data = records.get("d").data;
  await assert.rejects(reader.getTuple(b),{code:"ai.agent_checkpoint_invalid"});
  records.delete("a");
  await assert.rejects(reader.getTuple(c),{code:"ai.agent_checkpoint_invalid"});
});

test("the execute schema permits explicit long leases within the representable reply timer", async () => {
  const { DesktopSandbox } = await import("../dist/test-modules/sandbox.js");
  const { COMMAND_TIMEOUT_MAX_MS } = await import("../dist/test-modules/protocol.js");
  const schema = new DesktopSandbox(new RunControl(async () => {}), true).commandTool().schema;
  for(const runtime of ["wsl-bash","windows-cmd","windows-powershell"]) {
    for (const timeoutMs of [undefined, 0, 1, 360000, 360001, COMMAND_TIMEOUT_MAX_MS, COMMAND_TIMEOUT_MAX_MS + 1]) {
      const accepted = timeoutMs === undefined || (timeoutMs > 0 && timeoutMs <= COMMAND_TIMEOUT_MAX_MS);
      assert.equal(schema.safeParse({runtime,command:"echo fixture",timeoutMs}).success, accepted);
    }
  }
});

test("the host reply follows the explicit deadline while preserving default and late-reply handling", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const frames = [];
  const control = new RunControl(async frame => { frames.push(frame); });
  const start = (id, args) => control.callSandbox("execute", id, args);
  const send = frame => control.receive({ sandboxResult: { id: frame.id, output: "ok", isError: false } });

  const previous = start("default", { operation: "run" });
  const expired = assert.rejects(previous, { code: "ai.agent_operation_uncertain" });
  t.mock.timers.tick(395_000);
  await expired;
  send(frames.at(-1));

  for (const [operation, elapsed] of [["run", 395_001], ["runWindows", 455_001]]) {
    const continued = start(operation, { operation, timeoutMs: 420_000 });
    t.mock.timers.tick(elapsed);
    send(frames.at(-1));
    assert.equal((await continued).output, "ok");
  }
  const running = start("cancel", { operation: "run", timeoutMs: 420_000 });
  const cancelled = assert.rejects(running, /cancelled fixture/);
  control.stop(new Error("cancelled fixture"));
  await cancelled;
});

test("initial pause blocks the model and its memory snapshot", async t => {
  const { config, provider, runSidecar, sse } = await import("./fixture.mjs");
  const server = await provider(()=>sse("chatCompletions",{text:"done"}));
  t.after(()=>server.close());
  let resumed = false;
  const result = await runSidecar(config(server.url,{desktopMemory:true}), {
    initial:[{paused:true}],
    frame(event,{write}) {
      if(event.type === "state" && event.paused) {
        assert.equal(server.requests.length,0);
        resumed = true;
        write({paused:false});
      }
      if (event.type === "storage" && event.request.op === "memorySnapshot") {
        assert.ok(resumed);
        write({storageResult:{id:event.id,value:{text:"",revision:"1:true"}}});
      }
    },
  });
  assert.ok(resumed);
  assert.equal(result.text,"done");
  assert.equal(server.requests.length,1);
});
