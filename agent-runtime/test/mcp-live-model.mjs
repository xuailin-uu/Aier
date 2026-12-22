// Only the model's decisions are scripted. Every plan, plugin ID, tool alias,
// schema and result must arrive in the actual conversation.
import assert from "node:assert/strict";
import { provider, sse } from "./fixture.mjs";

const registry = registryName => ({ registryName });
const remote = (displayName, url) => ({
  direct: { displayName, config: { type: "remote", transport: "streamableHttp", url, headerNames: [] } },
});
const cases = [
  ["learn", registry("com.microsoft/microsoft-learn-mcp"),
    "microsoft_docs_search", { query: "Azure Functions" }, /Azure Functions/i],
  ["memory", registry("io.github.modelcontextprotocol/server-memory"),
    "read_graph", {}, /entities.*relations/s],
  ["context7", { marketIdentifier: "upstash-context7" },
    "resolve-library-id", { libraryName: "react", query: "React useState documentation" }, /Context7-compatible library ID: .*react/i],
  ["svelte", { manifestUrl: "https://raw.githubusercontent.com/sveltejs/ai-tools/main/packages/mcp-stdio/server.json" },
    "get-documentation", { section: "svelte/overview" }, /Svelte is a framework/i],
  ["cloudflare", remote("Cloudflare Docs", "https://docs.mcp.cloudflare.com/mcp"),
    "search_cloudflare_documentation", { query: "Workers fetch handler" }, /developers\.cloudflare\.com/],
  ["openai", remote("OpenAI Docs", "https://developers.openai.com/mcp"),
    "list_openai_docs", { limit: 1 }, /url_without_anchor/],
  ["aws", remote("AWS Knowledge", "https://knowledge-mcp.global.api.aws"),
    "aws___list_regions", {}, /us-east-1/],
  ["deepwiki", remote("DeepWiki", "https://mcp.deepwiki.com/mcp"),
    "read_wiki_structure", { repoName: "modelcontextprotocol/servers" }, /overview|introduction/i],
  ["nuxt", remote("Nuxt", "https://nuxt.com/mcp"),
    "get-module", { slug: "image" }, /@nuxt\/image/i],
  ["tanstack", remote("TanStack", "https://mcp.tanstack.com/mcp"),
    "tanstack_catalog", {}, /TanStack Start/],
];

function* verifyCall(pluginId, name, args, expected) {
  const connected = yield { action: "connect", pluginId };
  const slug = name.replaceAll("-", "_").slice(0, 29).replace(/_+$/, "");
  const tool = connected.tools.find(t => t.name.includes("__" + slug + "_"));
  assert.ok(tool, "missing tool " + name);
  const live = tool.inputSchema ? tool : (yield { action: "describe", tool: tool.name });
  assert.equal(live.name, tool.name);
  assert.ok(live.inputSchema);
  const reply = yield { action: "call", tool: tool.name, arguments: args };
  // Large results have a host-generated preview. The Rust test also checks the
  // persisted success status, including the server's isError flag.
  const text = reply.preview ?? JSON.stringify(reply.content);
  assert.ok(!reply.isError && text && expected.test(text), "unexpected result for " + name);
}

function* matrix() {
  let first;
  const installedIds = new Set();
  for (const [id, target, name, args, expected] of cases) {
    console.error("Checking", id);
    // Catalog matches can be third-party wrappers. For direct installs use
    // the separately reviewed publisher URL, never the first fuzzy match.
    const query = target.registryName ?? target.direct?.displayName ?? (id === "context7" ? "Context7" : "Svelte");
    const source = target.registryName ? "officialRegistry" : "lobeHub";
    const found = yield { action: "search", source, query };
    assert.ok(Array.isArray(found.candidates));
    if (target.registryName) assert.ok(found.candidates.some(c => c.registryName === target.registryName));
    if (target.marketIdentifier) assert.ok(found.candidates.some(c => c.marketIdentifier === target.marketIdentifier));
    console.error("Search", source, found.candidates.length, "candidates");
    const plan = yield { action: "prepare", target };
    assert.ok(plan.planId && !plan.existingPluginId);
    const version = id === "memory" ? "2.2.2" : undefined;
    const option = plan.options.find(o => o.kind === (version ? "npm" : "remote")
      && (!version || o.version === version) && !o.fields.some(f => f.required));
    assert.ok(option, "missing reviewed credential-free option");
    const installed = yield { action: "install", planId: plan.planId, optionId: option.optionId, values: {} };
    const { pluginId } = installed;
    assert.ok(pluginId && !installedIds.has(pluginId));
    installedIds.add(pluginId);
    const detail = yield { action: "inspect", pluginId };
    assert.ok(detail.plugin.enabled, detail.errorCode ?? "disabled");
    assert.equal(detail.oauthConfigured, false);
    assert.ok(!Object.values(detail.secretConfigured).some(Boolean));
    const saved = yield { action: "configure", pluginId, values: {} };
    assert.equal(saved.testStatus, "healthy");
    const test = yield { action: "test", pluginId };
    assert.equal(test.status, "healthy");
    assert.ok(test.tools > 0);
    yield* verifyCall(pluginId, name, args, expected);
    first ??= [pluginId, name, args, expected];
    console.error("PASS", id, installed.source, installed.transport, test.tools, name);
  }
  assert.equal(installedIds.size, 10);
  yield* verifyCall(...first);
  console.error("PASS reconnect first plugin");
}

const flow = matrix();
const counts = new Map();
let pending;
let reference;
let buffer = "";
function advance(body) {
  assert.ok(body.tools.some(t => ["mcp", "manage_mcp"].includes(t.function.name)));
  if (!pending) return flow.next();
  const last = body.messages.at(-1);
  assert.equal(last.tool_call_id, pending);
  let content = last.content;
  if (content.startsWith("read_evidence ") || content.startsWith("read ")) {
    const [pointer, ...lines] = content.split("\n");
    const [tool] = pointer.split(" ", 1);
    const preview = (tool === "read" ? lines : lines.slice(1)).join("\n");
    if (pending.startsWith("call-") && preview && !preview.startsWith("Full MCP result saved.")) {
      return flow.next({ preview });
    }
    reference = JSON.parse(pointer.slice(tool.length + 1));
    buffer = "";
  } else if (reference) {
    const page = JSON.parse(content);
    assert.equal(typeof page.text, "string");
    buffer += page.text;
    assert.ok(buffer.length <= 128 * 1024);
    reference.offset = page.next;
    if (page.next == null) {
      content = buffer;
      reference = undefined;
    }
  }
  if (reference) return { value: { action: "read_evidence", ...reference } };
  if (!content.startsWith("{")) throw Error(pending + " " + content.split(":")[0].slice(0, 64));
  return flow.next(JSON.parse(content));
}

const server = await provider(({ body }, step) => {
  try {
    const next = advance(body);
    if (next.done) {
      console.error("Actions", JSON.stringify(Object.fromEntries(counts)));
      return sse("chatCompletions", { text: "MCP matrix verified" });
    }
    const { action, ...args } = next.value;
    counts.set(action, (counts.get(action) ?? 0) + 1);
    pending = action + "-" + step;
    const compact = body.tools.some(t => t.function.name === "mcp");
    const call = action === "read_evidence"
      ? { id: pending, name: compact ? "read" : action, args }
      : compact ? { id: pending, name: "mcp", args: { op: "manage", input: next.value } }
        : { id: pending, name: "manage_mcp", args: { request: next.value } };
    return sse("chatCompletions", { calls: [call] });
  } catch (error) {
    console.error("FAIL", pending, error.message.slice(0, 160));
    return sse("chatCompletions", { text: "MCP matrix failed" });
  }
});
console.log(server.url);
process.stdin.resume();
process.stdin.on("end", () => server.close());
