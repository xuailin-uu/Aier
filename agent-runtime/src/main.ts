import { AgentFailure, configuration, diagnostic, errorCode, projectPreparation, FRAME_LIMIT, FrameReader, RunControl } from "./protocol.js";

let written = 0;
let disconnected = false;
async function emit(frame: Record<string, unknown>) {
  const payload = JSON.stringify(frame) + "\n";
  const size = Buffer.byteLength(payload);
  const write = (line: string) => new Promise<void>((resolve, reject) => process.stdout.write(line, err => err ? reject(err) : resolve()));
  if (frame.type === "modelTrace" && size >= FRAME_LIMIT) {
    // Large wire requests still use the existing private-pipe frame limit.
    let part = 0;
    for (let offset = 0; offset < payload.length; part++) {
      let end = Math.min(offset + 2 * 1024 * 1024, payload.length);
      if (end < payload.length && /[\uD800-\uDBFF]/.test(payload[end - 1]!)) end--;
      await write(JSON.stringify({ type: "modelTracePart", part, last: end === payload.length, text: payload.slice(offset, end) }) + "\n");
      offset = end;
    }
    return;
  }
  if (frame.type !== "modelTrace") {
    const limit = frame.type === "error" ? FRAME_LIMIT : FRAME_LIMIT - 4096;
    if (written + size > limit) throw new AgentFailure("ai.response_too_large");
    written += size;
  }
  await write(payload);
}

const control = new RunControl(emit);
const reader = new FrameReader();
const preparation = process.argv.includes("--prewarm-project") ? Promise.withResolvers<unknown>() : null;
let awaitingPreparation = Boolean(preparation);
void preparation?.promise.catch(() => undefined);
const initial = Promise.withResolvers<unknown>();
void initial.promise.catch(() => undefined);
let received = false;
function stop(error: unknown) {
  control.stop(error);
  preparation?.reject(error);
  initial.reject(error);
}
process.stdin.on("data", (chunk: Buffer) => {
  try {
    reader.feed(chunk, raw => {
      if (control.abort.signal.aborted) return;
      if (awaitingPreparation && preparation) {
        awaitingPreparation = false;
        preparation.resolve(raw);
        return;
      }
      if (received) control.receive(raw);
      else { received = true; initial.resolve(raw); }
    });
  } catch {
    stop(new AgentFailure("ai.agent_protocol_error"));
  }
});
function disconnect() {
  disconnected = true;
  stop(new AgentFailure("ai.cancelled"));
}
process.stdin.once("end", disconnect);
process.stdin.once("error", disconnect);
process.stdout.once("error", disconnect);
try {
  // Only the project standby loads the SDK before receiving a turn or credentials.
  // Reuse the same module instance once Rust assigns this child to the first send.
  const preloaded = preparation ? await import("./agent.js") : undefined;
  const assembled = preloaded && preparation
    ? preloaded.assemble(projectPreparation.parse(await preparation.promise), control, true)
    : undefined;
  if (assembled) await emit({ prepared: true });
  const value = configuration.safeParse(await initial.promise);
  if (!value.success) {
    const toolIssue = value.error.issues.find(issue => issue.path[0] === "mcpTools");
    if (toolIssue?.code === "too_big" && toolIssue.path.length === 1) throw new AgentFailure("ai.agent_tool_limit");
    throw new AgentFailure(toolIssue ? "ai.agent_protocol_error" : "ai.agent_invalid_request");
  }
  control.abort.signal.throwIfAborted();
  if (value.data.project) {
    for (const key of ["TEMP", "TMP", "TMPDIR"]) process.env[key] = value.data.project.tempDirectory;
  }
  const { run } = preloaded ?? await import("./agent.js");
  await diagnostic(emit, "runtime", "started");
  await run(value.data, control, assembled, process.argv.includes("--swe-bench-bash-only"));
} catch (caught) {
  const error = control.abort.signal.aborted ? control.abort.signal.reason : caught;
  control.stop(error);
  if (!disconnected) {
    await diagnostic(emit, "runtime", "failed", 0, performance.now(), error).catch(() => undefined);
    try {
      const budget = error instanceof AgentFailure ? error.budget : undefined;
      await emit({ type: "error", code: errorCode(error), ...(budget ? { budget } : {}) });
    } catch { process.exitCode = 1; }
  }
} finally {
  process.stdin.destroy();
  // Let libuv finish outstanding Windows pipe/socket closes before tearing down the loop.
  // An SDK handle must not retain a disconnected child indefinitely.
  setTimeout(() => process.exit(process.exitCode ?? 0), 1000).unref();
}
