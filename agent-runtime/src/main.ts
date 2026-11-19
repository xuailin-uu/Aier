import { AgentFailure, configuration, diagnostic, errorCode, FRAME_LIMIT, FrameReader, RunControl } from "./protocol.js";

let written = 0;
let disconnected = false;
async function emit(frame: Record<string, unknown>) {
  const payload = JSON.stringify(frame) + "\n";
  written += Buffer.byteLength(payload);
  if (written > FRAME_LIMIT) throw new AgentFailure("ai.response_too_large");
  await new Promise<void>((resolve, reject) => process.stdout.write(payload, err => err ? reject(err) : resolve()));
}

const control = new RunControl(emit);
const reader = new FrameReader();
const initial = Promise.withResolvers<unknown>();
let received = false;
function stop(error: unknown) {
  control.stop(error);
  initial.reject(error);
}
process.stdin.on("data", (chunk: Buffer) => {
  try {
    reader.feed(chunk, raw => {
      if (control.abort.signal.aborted) return;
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
const timer = setTimeout(() => stop(new AgentFailure("ai.agent_timeout")), 600_000);
try {
  const value = configuration.safeParse(await initial.promise);
  if (!value.success) {
    const toolIssue = value.error.issues.find(issue => issue.path[0] === "mcpTools");
    if (toolIssue?.code === "too_big" && toolIssue.path.length === 1) throw new AgentFailure("ai.agent_tool_limit");
    throw new AgentFailure(toolIssue ? "ai.agent_protocol_error" : "ai.agent_invalid_request");
  }
  control.abort.signal.throwIfAborted();
  const { run } = await import("./agent.js");
  await diagnostic(emit, "runtime", "started");
  await run(value.data, control);
} catch (caught) {
  const error = control.abort.signal.aborted ? control.abort.signal.reason : caught;
  if (!disconnected) {
    try {
      await diagnostic(emit, "runtime", "failed", 0, performance.now(), error);
      await emit({ type: "error", code: errorCode(error) });
    } catch { process.exitCode = 1; }
  }
} finally {
  clearTimeout(timer);
  process.stdin.destroy();
  // Let libuv finish outstanding Windows pipe/socket closes before tearing down the loop.
  // An SDK handle must not retain a disconnected child indefinitely.
  setTimeout(() => process.exit(process.exitCode ?? 0), 1000).unref();
}
