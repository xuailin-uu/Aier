// Local provider used by the Windows Rust integration test. Only tool replies carry the markers.
import { provider, sse } from "./fixture.mjs";

const server = await provider(({body}) => {
  const tools = body.tools ?? [];
  if (!tools.length) return sse("chatCompletions", {text: "fixture readiness"});
  const remote = tools.filter(def => def.function.name.startsWith("mcp__"));
  const results = body.messages.filter(m => m.role === "tool");
  if (!results.length) {
    const calls = remote.map(({function: tool}, index) =>
      ({id: "probe-" + index, name: tool.name, args: {value: 21}}));
    if (body.messages.some(m => m.role === "user" && JSON.stringify(m.content).includes("/project/source.txt"))) {
      const name = tools.some(def => def.function.name === "bash") ? "bash" : "execute";
      calls.unshift({id: "project-file", name, args: {command: "cat /project/source.txt"}});
    }
    return sse("chatCompletions", {calls});
  }
  const values = results.map(m => {
    if (m.tool_call_id === "project-file") return m.content;
    const envelope = JSON.parse(m.content);
    const reply = JSON.parse(envelope.content[0].text);
    return reply.marker + "=" + reply.value;
  });
  return sse("chatCompletions", {text: values.join(" ")});
});
process.stdout.write(server.url + "\n");
process.stdin.resume();
process.stdin.on("end", () => server.close());
