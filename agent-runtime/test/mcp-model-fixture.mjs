// Local provider used by the Windows Rust integration test. Only tool replies carry the markers.
import { provider, sse } from "./fixture.mjs";

const server = await provider(({body}, turn) => {
  const remote = body.tools.filter(def => def.function.name.startsWith("mcp__"));
  if (turn === 1) {
    return sse("chatCompletions", {calls: remote.map(({function: tool}, index) =>
      ({id: "probe-" + index, name: tool.name, args: {value: 21}}))});
  }
  const values = body.messages.filter(m => m.role === "tool").map(m => {
    const envelope = JSON.parse(m.content);
    const reply = JSON.parse(envelope.content[0].text);
    return reply.marker + "=" + reply.value;
  });
  return sse("chatCompletions", {text: values.join(" ")});
});
process.stdout.write(server.url + "\n");
process.stdin.resume();
process.stdin.on("end", () => server.close());
