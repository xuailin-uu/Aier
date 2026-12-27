// Local provider used by the Windows Rust integration test. Only tool replies carry the markers.
import { provider, sse } from "./fixture.mjs";

const server = await provider(({ body }) => {
  const names = (body.tools ?? []).map(def => def.function.name);
  if (!names.length) return sse("chatCompletions", { text: "fixture readiness" });

  const results = body.messages.filter(m => m.role === "tool");
  const catalog = results.find(m => m.tool_call_id === "probe-directory");
  const compact = names.includes("mcp");
  if (compact && !catalog) {
    return sse("chatCompletions", {
      calls: [{ id: "probe-directory", name: "mcp", args: { op: "find" } }],
    });
  }
  const replies = results.filter(m => m !== catalog);
  if (!replies.length) {
    const ids = catalog
      ? JSON.parse(catalog.content).map(entry => entry.id)
      : names.filter(name => name.startsWith("mcp__"));
    if (ids.length !== 2) throw Error("Expected both selected MCP probes");
    const calls = ids.map((id, index) => ({
      id: "probe-" + index,
      name: compact ? "mcp" : id,
      args: compact ? { op: "call", id, input: { value: 21 } } : { value: 21 },
    }));
    if (body.messages.some(m => m.role === "user" && JSON.stringify(m.content).includes("/project/source.txt"))) {
      const name = names.includes("bash") ? "bash" : "execute";
      calls.unshift(names.includes("read")
        ? { id: "project-file", name: "read", args: { path: "/project/source.txt" } }
        : { id: "project-file", name, args: { command: "cat /project/source.txt" } });
    }
    return sse("chatCompletions", { calls });
  }
  const values = replies.map(m => {
    if (m.tool_call_id === "project-file") {
      return Array.isArray(m.content) ? m.content.map(block => block.text).join("") : m.content;
    }
    const envelope = JSON.parse(m.content);
    const reply = JSON.parse(envelope.content[0].text);
    return reply.marker + "=" + reply.value;
  });
  return sse("chatCompletions", { text: values.join(" ") });
});
process.stdout.write(server.url + "\n");
process.stdin.resume();
process.stdin.on("end", () => server.close());
