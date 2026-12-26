import assert from "node:assert/strict";
import test from "node:test";
import { bundled, config, provider, runSidecar, sse, toolDef } from "./fixture.mjs";

const readAction = { name: "read", id: "read-fixture", args: { path: "README.md", offset: 0, count: 2 } };
const proof = "CORE_RECEIPT_286";
const localProject = { context: "Project rules: preserve the fixture", timezone: "UTC", writable: true, tempDirectory: "/tmp" };
const completed = "Verified.";
const run = (url, options = {}) => config(url, { toolProtocol: undefined, project: localProject, ...options });
const item = (format, body) => format === "gemini" ? body.tools.flatMap(t => t.functionDeclarations ?? [])
  : body.tools.map(t => t.function ?? t);
const wireSchema = tool => tool.parameters ?? tool.input_schema ?? tool.parametersJsonSchema;

for (const format of ["chatCompletions", "responses", "anthropicMessages", "gemini"]) {
  test("core tools use the minimal schema and replay the original call in " + format, async t => {
    const server = await provider((_, step) => {
      if (format === "gemini") {
        const part = step === 1 ? { functionCall: { name: "read", args: readAction.args }, thoughtSignature: "fixture-signature" } : { text: completed };
        return { data: "data: " + JSON.stringify({ candidates: [{ content: { parts: [part] }, finishReason: "STOP" }] }) + "\n\n" };
      }
      return sse(format, step === 1 ? { calls: [readAction] } : { text: completed });
    });
    t.after(() => server.close());
    const paths = [];
    const response = await runSidecar(run(server.url, { format }), { frame(event, { write }) {
      if (event.type !== "sandboxRequest") return;
      assert.equal(event.name, "read_file");
      assert.equal(event.arguments.readQuery.offset, 0);
      assert.equal(event.arguments.readQuery.limit, 2);
      paths.push(event.arguments.readQuery.path);
      write({ sandboxResult: { id: event.id, output: JSON.stringify({ output: "1\t" + proof + "\n", exitCode: 0, truncated: false }), isError: false } });
    } });
    assert.equal(response.frames.at(-1)?.type, "done", JSON.stringify(response.frames.at(-1)));
    assert.equal(response.text, completed);
    assert.deepEqual(paths, ["/project/README.md"]);
    assert.equal(server.requests.length, 2);
    const first = server.requests[0].body;
    const tools = item(format, first);
    assert.deepEqual(tools.map(tool => tool.name), ["read", "search", "write", "edit", "bash", "plan", "ask_user"]);
    const schema = wireSchema(tools[0]);
    assert.deepEqual(Object.keys(schema.properties), ["path", "offset", "count"]);
    assert.deepEqual(schema.required, ["path"]);
    const second = JSON.stringify(server.requests[1].body);
    assert.ok(second.includes(proof));
    if (format === "gemini") {
      assert.match(second, /"functionResponse":\{"name":"read"/);
      assert.ok(second.includes("fixture-signature"));
    } else {
      assert.ok(second.includes(readAction.id));
      assert.match(second, /"name":"read"/);
    }
    assert.ok(!second.includes('"name":"read_file"'));
  });
}

test("selected MCP tool is indexed in the first request and callable via mcp call without upfront schema", async t => {
  const remote = "mcp__fixture__facts";
  const calls = [
    { id: "call", name: "mcp", args: { op: "call", id: remote, input: { value: 0 } } },
  ];
  const server = await provider((_, n) => sse("chatCompletions", n <= calls.length ? { calls: [calls[n - 1]] } : { text: completed }));
  t.after(() => server.close());
  const counts = { model: 0, tool: 0 };
  const dispatched = [];
  const result = await runSidecar(run(server.url, {
    skillsEnabled: true, mcpManagement: true, scheduledRun: false, archiveAccess: true, mcpTools: [toolDef(remote)],
    project: { ...localProject, git: { kind: "worktree", files: [".gitignore"] } },
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    if (event.type === "sandboxRequest") write({ sandboxResult: { id: event.id, output: '{"catalog":[],"activations":[]}', isError: false } });
    if (event.type === "mcpRequest") {
      dispatched.push([event.name, event.arguments]);
      write({ mcpResult: { id: event.id, output: proof, isError: false } });
    }
  } });
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(result.text, completed);
  const [first, last] = server.requests.map(request => request.body);
  assert.deepEqual(item("chatCompletions", first).map(tool => tool.name),
    ["read", "search", "write", "edit", "bash", "plan", "skill", "mcp", "project", "capability", "ask_user", "task"]);
  assert.doesNotMatch(JSON.stringify(first), /project_edit|project_git|write_todos|render_chart|render_ui|current_datetime/);
  assert.match(first.messages[0].content, /Selected MCP servers/);
  assert.match(first.messages[0].content, /fixture.*facts/);
  assert.equal(last.messages.find(m => m.tool_call_id === "call").content, proof);
  assert.deepEqual(dispatched, [[remote, { value: 0 }]]);
});

test("web search priority is present alongside the actual provider tools", async t => {
  const all = [];
  for (const profile of ["native", "desktop", "desktop-only", "fallback"]) {
    const server = await provider((_, n) => sse(profile === "native" ? "responses" : "chatCompletions",
      (profile === "desktop" || profile === "desktop-only") && n === 1
        ? { calls: [{ id: "public-search", name: "search_web", args: { query: "fixture query" } }] }
        : { text: completed }));
    t.after(() => server.close());
    const desktop = profile !== "fallback";
    const remote = "mcp__fixture__web_search";
    const result = await runSidecar(run(server.url, {
      ...(profile === "native" ? { format: "responses", hostedTools: [{ type: "web_search" }] } : {}),
      ...(desktop ? { desktopWebSearch: true } : {}),
      ...(desktop && profile !== "desktop-only" ? { mcpTools: [toolDef(remote)] } : {}),
    }), { frame(event, { write }) {
      if (event.type === "sandboxRequest") {
        assert.equal(event.name, "search_web");
        assert.equal(event.arguments.query, "fixture query");
        all.push(event.name);
        write({ sandboxResult: { id: event.id, output: JSON.stringify({ sources: [{
          content: proof, parseStatus: "success", contentOrigin: "firecrawlMarkdown",
        }] }), isError: false } });
      }
    } });
    assert.equal(result.frames.at(-1).type, "done");
    const first = server.requests[0].body;
    const names = item(profile === "native" ? "responses" : "chatCompletions", first).map(tool => tool.name);
    assert.equal(names.includes(remote), false);
    assert.equal(names.includes("search_web"), desktop);
    const prompt = profile === "native" ? first.instructions : first.messages[0].content;
    assert.match(prompt, /only when the applicable search tools are unavailable/);
    if (profile === "native") {
      assert.ok(first.tools.some(tool => tool.type === "web_search"));
      assert.ok(prompt.indexOf("native web search first") < prompt.indexOf("Selected MCP servers catalog"));
    }
    if (profile === "desktop") {
      assert.match(prompt, /Selected MCP servers \(1 servers, 1 tools/);
      assert.ok(prompt.indexOf("Selected MCP servers catalog") < prompt.indexOf("Use search_web"));
    }
    if (profile === "desktop-only") {
      assert.ok(!names.some(name => name === "web_search" || name.startsWith("mcp__")));
      assert.doesNotMatch(prompt, /native web search first|Selected MCP servers/);
    }
    if (profile === "desktop" || profile === "desktop-only") {
      const messages = server.requests[1].body.messages;
      const reply = messages.find(message => message.tool_call_id === "public-search");
      assert.match(reply.content, new RegExp(proof));
    }
  }
  assert.deepEqual(all, ["search_web", "search_web"]);
});

test("dynamic MCP search discovers and loads tools across many servers without truncation", async t => {
  const codebaseTools = Array.from({ length: 17 }, (_, i) => ({
    ...toolDef(`mcp__Codebase__tool_${String(i).padStart(2, "0")}`),
    serviceName: "Codebase Memory",
    toolName: `tool_${String(i).padStart(2, "0")}`,
    description: "Code graph inspection helper",
  }));
  const context7Tools = ["resolve-library-id", "query-docs"].map(name => ({
    ...toolDef(`mcp__Context7__${name.replaceAll("-", "_")}`),
    serviceName: "Context7",
    toolName: name,
    description: "Query library documentation",
  }));
  const tavilyTools = [
    { name: "mcp__Tavily__tavily_search", serviceName: "Tavily MCP 服务器", toolName: "tavily_search", description: "Search the web for current information", inputSchema: { type: "object", properties: { query: { type: "string" } }, required: ["query"], additionalProperties: false } },
    { name: "mcp__Tavily__tavily_extract", serviceName: "Tavily MCP 服务器", toolName: "tavily_extract", description: "Extract content from web URLs", inputSchema: { type: "object", properties: { urls: { type: "array", items: { type: "string" } } }, required: ["urls"], additionalProperties: false } },
    { name: "mcp__Tavily__tavily_crawl", serviceName: "Tavily MCP 服务器", toolName: "tavily_crawl", description: "Crawl a website", inputSchema: { type: "object", properties: { url: { type: "string" } }, required: ["url"], additionalProperties: false } },
    { name: "mcp__Tavily__tavily_map", serviceName: "Tavily MCP 服务器", toolName: "tavily_map", description: "Map website URLs", inputSchema: { type: "object", properties: { url: { type: "string" } }, required: ["url"], additionalProperties: false } },
  ];
  const allMcp = [...codebaseTools, ...context7Tools, ...tavilyTools];
  const dispatched = [];
  const server = await provider((_, n) => sse("chatCompletions",
    n === 1 ? { calls: [{ id: "find", name: "mcp", args: { op: "find", query: "网页搜索" } }] }
    : n === 2 ? { calls: [{ id: "direct", name: "mcp__Tavily__tavily_search", args: { query: "cloudflare outage" } }] }
    : { text: completed }));
  t.after(() => server.close());
  const result = await runSidecar(run(server.url, { desktopWebSearch: true, mcpTools: allMcp }), {
    frame(event, { write }) {
      if (event.type === "mcpRequest") {
        dispatched.push([event.name, event.arguments]);
        write({ mcpResult: { id: event.id, output: "tavily-live-result", isError: false } });
      }
    },
  });
  assert.equal(result.frames.at(-1).type, "done");
  const first = server.requests[0].body;
  const second = server.requests[1].body;
  const firstNames = item("chatCompletions", first).map(tool => tool.name);
  const secondNames = item("chatCompletions", second).map(tool => tool.name);
  assert.equal(firstNames.some(name => name.startsWith("mcp__")), false);
  assert.match(first.messages[0].content, /Tavily MCP 服务器 \(4\):.*tavily_search/);
  assert.match(first.messages[0].content, /Context7 \(2\):.*query-docs/);
  assert.match(first.messages[0].content, /Codebase Memory \(17\):/);
  assert.ok(secondNames.includes("mcp__Tavily__tavily_search"));
  assert.deepEqual(dispatched, [["mcp__Tavily__tavily_search", { query: "cloudflare outage" }]]);
});

test("400 deferred MCP tools remain fully searchable, paginated, dynamically loaded and callable", async t => {
  const realSchema = {
    type: "object",
    properties: { query: { type: "string" }, topK: { type: "integer" } },
    required: ["query"],
    additionalProperties: false,
  };
  const servers = Array.from({ length: 25 }, (_, s) => `Svc_${String(s).padStart(2, "0")}`);
  const target = "mcp__ZZZ_Target__deep_web_search";
  const allMcp = [];
  for (let s = 0; s < servers.length; s++) {
    for (let i = 0; i < 16; i++) {
      const idx = s * 16 + i;
      if (idx === 399) {
        allMcp.push({
          name: target,
          serviceName: "ZZZ Target Search",
          toolName: "deep_web_search",
          description: "Specialized final web search endpoint for verification",
          inputSchema: {},
          deferred: true,
        });
      } else {
        allMcp.push({
          name: `mcp__${servers[s]}__op_${String(idx).padStart(3, "0")}`,
          serviceName: `Service ${String(s).padStart(2, "0")}`,
          toolName: `op_${String(idx).padStart(3, "0")}`,
          description: `Background utility operation number ${idx}`,
          inputSchema: {},
          deferred: true,
        });
      }
    }
  }
  assert.equal(allMcp.length, 400);

  const schemaLookups = [];
  const dispatched = [];
  const server = await provider(({ body }, n) => {
    if (n === 1) return sse("chatCompletions", { calls: [{ id: "find", name: "mcp", args: { op: "find", query: "deep_web_search" } }] });
    if (n === 2) return sse("chatCompletions", { calls: [{ id: "desc", name: "mcp", args: { op: "describe", id: target } }] });
    if (n === 3) {
      const names = item("chatCompletions", body).map(tool => tool.name);
      assert.ok(names.includes(target), "target tool must be dynamically loaded into tools[] after describe");
      const def = item("chatCompletions", body).find(tool => tool.name === target);
      assert.deepEqual(def.parameters.required, ["query"]);
      return sse("chatCompletions", { calls: [{ id: "call-direct", name: target, args: { query: "needle-400", topK: 5 } }] });
    }
    return sse("chatCompletions", { text: completed });
  });
  t.after(() => server.close());

  const result = await runSidecar(run(server.url, { desktopWebSearch: true, mcpTools: allMcp }), {
    frame(event, { write }) {
      if (event.type === "sandboxRequest" && event.name === "lookup_mcp") {
        schemaLookups.push(event.arguments.tool);
        assert.equal(event.arguments.tool, target);
        write({ sandboxResult: { id: event.id, output: JSON.stringify(realSchema), isError: false } });
      } else if (event.type === "mcpRequest") {
        dispatched.push([event.name, event.arguments]);
        write({ mcpResult: { id: event.id, output: "found-400-ok", isError: false } });
      }
    },
  });
  assert.equal(result.frames.at(-1).type, "done", JSON.stringify(result.frames.at(-1)));
  assert.equal(result.text, completed);
  const first = server.requests[0].body;
  const firstNames = item("chatCompletions", first).map(tool => tool.name);
  assert.equal(firstNames.some(name => name.startsWith("mcp__")), false, "no raw MCP schemas upfront for 400 tools");
  assert.match(first.messages[0].content, /26 servers, 400 tools/);
  assert.match(first.messages[0].content, /ZZZ Target Search \(1\): deep_web_search/);
  const findResult = JSON.parse(server.requests[1].body.messages.find(m => m.tool_call_id === "find").content);
  assert.equal(findResult[0].id, target);
  assert.equal(findResult[0].deferred, true);
  assert.deepEqual(schemaLookups, [target]);
  assert.deepEqual(dispatched, [[target, { query: "needle-400", topK: 5 }]]);
});

test("400 non-deferred MCP tools paginate cleanly with zero missing entries", async t => {
  const allMcp = Array.from({ length: 400 }, (_, idx) => ({
    name: `mcp__Pool_${String(Math.floor(idx / 20)).padStart(2, "0")}__tool_${String(idx).padStart(3, "0")}`,
    serviceName: `Pool ${String(Math.floor(idx / 20)).padStart(2, "0")}`,
    toolName: `tool_${String(idx).padStart(3, "0")}`,
    description: idx === 387 ? "Unique needle quantum archive lookup" : `Generic helper tool ${idx}`,
    inputSchema: { type: "object", properties: { q: { type: "string" } }, additionalProperties: false },
  }));
  const seen = new Set();
  let step = 0;
  const server = await provider(({ body }) => {
    if (!body.tools?.length) return sse("chatCompletions", { text: "summary" });
    step++;
    if (step === 1) {
      // Batch first 13 pages (offsets 0..192) then remaining 12 pages (offsets 208..384) to verify all 400 entries quickly.
      const calls = Array.from({ length: 13 }, (_, i) => ({ id: `page-${i}`, name: "mcp", args: { op: "find", offset: i * 16 } }));
      return sse("chatCompletions", { calls });
    }
    if (step === 2) {
      for (let i = 0; i < 13; i++) {
        const parsed = JSON.parse(body.messages.find(m => m.tool_call_id === `page-${i}`).content);
        for (const entry of parsed.tools) seen.add(entry.id);
        assert.equal(parsed.nextOffset, (i + 1) * 16);
      }
      const calls = Array.from({ length: 12 }, (_, i) => ({ id: `page-${i + 13}`, name: "mcp", args: { op: "find", offset: (i + 13) * 16 } }));
      return sse("chatCompletions", { calls });
    }
    if (step === 3) {
      for (let i = 13; i < 25; i++) {
        const parsed = JSON.parse(body.messages.find(m => m.tool_call_id === `page-${i}`).content);
        for (const entry of parsed.tools) seen.add(entry.id);
        assert.equal(parsed.nextOffset, i === 24 ? null : (i + 1) * 16);
      }
      return sse("chatCompletions", { calls: [{ id: "needle", name: "mcp", args: { op: "find", query: "quantum archive" } }] });
    }
    const needle = body.messages.find(m => m.tool_call_id === "needle");
    const found = JSON.parse(needle.content);
    assert.equal(found.length, 1);
    assert.equal(found[0].id, "mcp__Pool_19__tool_387");
    return sse("chatCompletions", { text: completed });
  });
  t.after(() => server.close());
  const result = await runSidecar(run(server.url, { mcpTools: allMcp }));
  assert.equal(result.frames.at(-1).type, "done", JSON.stringify(result.frames.at(-1)));
  assert.equal(seen.size, 400);
  assert.ok(seen.has("mcp__Pool_19__tool_387"));
});

test("hidden project tools cannot dispatch even when the project has real Git metadata", async t => {
  const server = await provider((_, n) => sse("chatCompletions", n === 1 ? {
    calls: [{ id: "hidden", name: "project_git", args: { action: "commit" } }],
  } : { text: completed }));
  t.after(() => server.close());
  const result = await runSidecar(run(server.url, { project: { ...localProject, git: { kind: "worktree", files: [] } } }));
  assert.equal(server.requests.length, 2);
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(result.frames.some(f => f.type === "sandboxRequest" || f.type === "tool"), false);
  assert.match(JSON.stringify(server.requests[1].body.messages), /Choose a tool listed in this request/);
});

test("core MCP management can inspect and test without a selected service or prompt keywords", async t => {
  const calls = [
    { name: "mcp", id: "actions", args: { op: "describe", id: "manage_mcp" } },
    { name: "mcp", id: "contract", args: { op: "describe", id: "manage_mcp.test" } },
    { name: "mcp", id: "test-plugin", args: { op: "manage", input: { action: "test", pluginId: "installed-fixture" } } },
  ];
  const server = await provider((_, n) => sse("chatCompletions", n <= calls.length
    ? { calls: [calls[n - 1]] } : { text: completed }));
  t.after(() => server.close());
  const dispatched = [];
  const result = await runSidecar(run(server.url, { mcpManagement: true }), { frame(event, { write }) {
    if (event.type !== "mcpRequest") return;
    dispatched.push([event.name, event.arguments]);
    write({ mcpResult: { id: event.id, output: '{"testStatus":"healthy"}', isError: false } });
  } });
  const [first, actions, contract, last] = server.requests.map(entry => entry.body);
  assert.ok(item("chatCompletions", first).some(tool => tool.name === "mcp"));
  assert.ok(!item("chatCompletions", first).some(tool => tool.name === "manage_mcp"));
  assert.doesNotMatch(JSON.stringify(first.tools), /prepareGithub|installed-fixture/);
  assert.match(actions.messages.find(m => m.tool_call_id === "actions").content, /setEnabled/);
  const schema = JSON.parse(contract.messages.find(m => m.tool_call_id === "contract").content);
  assert.deepEqual(schema.inputSchema.required, ["action", "pluginId"]);
  assert.equal(last.messages.find(m => m.tool_call_id === "test-plugin").content, '{"testStatus":"healthy"}');
  assert.deepEqual(dispatched, [["manage_mcp", { action: "test", pluginId: "installed-fixture" }]]);
  assert.equal(result.frames.at(-1).type, "done");
});

test("core MCP exposes a readable reference for a host-archived receipt", async t => {
  const task = crypto.randomUUID();
  const call = "archived-receipt";
  const path = `/conversation/evidence/${task}/${Buffer.from(call).toString("hex")}.txt`;
  const server = await provider(({ body }, n) => {
    if (n === 1) return sse("chatCompletions", { calls: [{ name: "mcp", id: call,
      args: { op: "manage", input: { action: "list" } } }] });
    if (n === 2) {
      const content = body.messages.find(m => m.tool_call_id === call).content;
      assert.equal(content.split("\n")[0], `read ${JSON.stringify({ path, offset: 0, count: 2048 })}`);
      return sse("chatCompletions", { calls: [{ name: "read", id: "page", args: { path, offset: 0, count: 2048, target: { kind: "end" } } }] });
    }
    assert.match(body.messages.find(m => m.tool_call_id === "page").content, /MCP_PAGE_BODY/);
    return sse("chatCompletions", { text: completed });
  });
  t.after(() => server.close());
  const result = await runSidecar(run(server.url, { archiveAccess: true, mcpManagement: true,
    session: { thread: crypto.randomUUID(), task, resume: false },
  }), { frame(event, { write }) {
    if (event.type === "mcpRequest") {
      const reference = { source: task, call, offset: 0, limit: 2048 };
      write({ mcpResult: { id: event.id, output: "Full MCP result saved. Read pages with read_evidence " + JSON.stringify(reference), isError: false } });
    }
    if (event.type !== "storage") return;
    if (event.request.op === "readEvidence") {
      assert.deepEqual(event.request.target, { kind: "end" });
      assert.equal(event.request.active, "page");
    }
    const value = event.request.op === "admit" ? 1 : event.request.op === "readEvidence"
      ? { text: "MCP_PAGE_BODY", next: null, complete: true } : null;
    write({ storageResult: { id: event.id, value } });
  } });
  assert.equal(result.text, completed);
  assert.equal(result.frames.at(-1).type, "done");
});

test("core Skill loads metadata then installs, activates and reads a pinned resource", async t => {
  const id = "project/compact-skill";
  const calls = [
    { name: "skill", id: "remote-search", args: { op: "find", query: "compact-skill", input: { remote: true } } },
    { name: "skill", id: "install-skill", args: { op: "install", input: { name: "compact-skill", scope: "project", source: "./verified-skill" } } },
    { name: "skill", id: "activate-skill", args: { op: "activate", id } },
    { name: "skill", id: "read-skill", args: { op: "read", id, input: { path: "references/fixture.md" } } },
  ];
  const server = await provider((_, n) => sse("chatCompletions", n <= calls.length
    ? { calls: [calls[n - 1]] } : { text: completed }));
  t.after(() => server.close());
  const dispatched = [];
  const activation = { skillId: id, revision: "rev-compact", contentHash: "hash", rootDir: "/skills/compact-skill",
    body: "PINNED_BODY", resources: ["references/fixture.md"], tools: [], reason: "called", state: "active" };
  const result = await runSidecar(run(server.url, { skillsEnabled: true,
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") write({ storageResult: { id: event.id, value: event.request.op === "admit" ? 1 : null } });
    if (event.type !== "sandboxRequest" || event.name !== "skills") return;
    const request = event.arguments;
    dispatched.push(request);
    const result = request.action === "startup" ? { catalog: [{ id, name: "compact-skill", source: "project",
      description: "METADATA_ONLY", status: "installed" }], activations: [] }
      : request.action === "activate" ? { result: { activated: id }, activations: [activation] }
      : request.action === "read" ? { content: "PINNED_RESOURCE" } : { cli: { exitCode: 0 } };
    write({ sandboxResult: { id: event.id, output: JSON.stringify(result), isError: false } });
  } });
  const [first, , beforeActivation, activated, last] = server.requests.map(entry => entry.body);
  assert.ok(!item("chatCompletions", first).some(tool => tool.name === "skills"));
  assert.match(JSON.stringify(first.messages), /METADATA_ONLY/);
  assert.doesNotMatch(JSON.stringify(beforeActivation.messages), /PINNED_BODY|PINNED_RESOURCE/);
  assert.match(JSON.stringify(activated.messages), /PINNED_BODY/);
  assert.doesNotMatch(JSON.stringify(activated.messages), /PINNED_RESOURCE/);
  assert.match(JSON.stringify(last.messages), /PINNED_RESOURCE/);
  assert.deepEqual(dispatched.map(request => request.action), ["startup", "search", "install", "activate", "read"]);
  assert.equal(dispatched[1].remote, true);
  assert.equal(result.frames.at(-1).type, "done");
});

test("plans retain ordered completion and ask_user does not fill in a recommendation", async t => {
  const calls = [
    { name: "plan", id: "add", args: { add: ["Check the fixture"] } },
    { name: "ask_user", id: "question", args: { questions: [{ question: "Which one?", options: ["A", "B"] }] } },
    { name: "plan", id: "complete", args: { complete: 1 } },
  ];
  const server = await provider((_, n) => sse("chatCompletions", n <= calls.length ? { calls: [calls[n - 1]] } : { text: completed }));
  t.after(() => server.close());
  const result = await runSidecar(run(server.url), { frame(event, { write }) {
    if (event.type !== "questionRequest") return;
    assert.deepEqual(event.questions, [{ question: "Which one?", options: [{ label: "A", description: "" }, { label: "B", description: "" }] }]);
    write({ questionResult: { id: event.id, isError: false, output: JSON.stringify({
      answers: [{ question: "Which one?", source: "choice", answer: "A" }],
    }) } });
  } });
  assert.equal(result.frames.at(-1).type, "done");
  assert.deepEqual(result.frames.filter(frame => frame.type === "todoSnapshot").map(frame => frame.todos[0]?.status), ["in_progress", "completed"]);
  assert.equal(server.requests[2].body.messages.find(m => m.tool_call_id === "question").name, "ask_user");
});

test("core search, write, edit and bash reuse scoped host operations and receipts", async t => {
  const path = "/project/fixture.txt";
  const requested = [
    { name: "search", id: "searching", args: { path: "/project", text: "known" } },
    { name: "write", id: "writing", args: { path: "fixture.txt", content: "original" } },
    { name: "edit", id: "editing", args: { path: "fixture.txt", oldText: "original", newText: "changed" } },
    { name: "bash", id: "checking", args: { command: "cat /project/fixture.txt", timeoutMs: 1000 } },
  ];
  const server = await provider((_, n) => sse("chatCompletions", n <= requested.length
    ? { calls: [requested[n - 1]] } : { text: completed }));
  t.after(() => server.close());
  let stored;
  const writes = [];
  const result = await runSidecar(run(server.url), { frame(event, { write }) {
    if (event.type !== "sandboxRequest") return;
    const args = event.arguments;
    let result;
    if (args.operation === "download") result = stored === undefined ? { error: "file_not_found" }
      : { error: null, data: Buffer.from(stored).toString("base64") };
    else if (args.operation === "upload") {
      assert.equal(args.path, path);
      stored = Buffer.from(args.data, "base64").toString("utf8");
      writes.push(stored);
      result = { error: null, receipt: { operations: [{ operation: event.name, path }], status: "written_and_verified" } };
    } else if (event.name === "grep") {
      assert.equal(args.readQuery.pattern, "known");
      result = { output: "", exitCode: 0, truncated: false };
    } else {
      assert.equal(event.name, "execute");
      assert.equal(args.command, "cat /project/fixture.txt");
      assert.equal(args.timeoutMs, 1000);
      result = { output: stored, exitCode: 0, truncated: false };
    }
    write({ sandboxResult: { id: event.id, output: JSON.stringify(result), isError: false } });
  } });
  assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.at(-1)));
  assert.deepEqual(writes, ["original", "changed"]);
  const history = server.requests.at(-1).body.messages;
  assert.match(history.find(m => m.tool_call_id === "editing").content, /Verified project writeback/);
  assert.match(history.find(m => m.tool_call_id === "checking").content, /changed/);
});

test("one bad core call does not dispatch or discard the independent call in its batch", async t => {
  const server = await provider((_, n) => sse("chatCompletions", n === 1 ? { calls: [
    { name: "read", id: "invalid", args: { path: { sentinel: "INVALID_VALUE_347" } } },
    readAction,
  ] } : { text: completed }));
  t.after(() => server.close());
  const dispatched = [];
  const result = await runSidecar(run(server.url), { frame(event, { write }) {
    if (event.type !== "sandboxRequest") return;
    dispatched.push(event.callId);
    write({ sandboxResult: { id: event.id, output: JSON.stringify({ output: "1\t" + proof + "\n", exitCode: 0, truncated: false }), isError: false } });
  } });
  assert.equal(result.frames.at(-1).type, "done");
  assert.deepEqual(dispatched, [readAction.id]);
  const history = server.requests.at(-1).body.messages;
  assert.doesNotMatch(JSON.stringify(history), /INVALID_VALUE_347/);
  assert.match(history.find(m => m.tool_call_id === "invalid").content, /read.path/);
  assert.match(JSON.stringify(history.find(m => m.tool_call_id === readAction.id).content), new RegExp(proof));
});

test("core task delegates a read-only child and returns its report under the parent call ID", async t => {
  let parent = 0;
  const server = await provider(({ body }) => {
    const child = JSON.stringify(body.messages).includes("You are the context-reader subagent");
    if (child) {
      assert.deepEqual(item("chatCompletions", body).map(tool => tool.name), ["read", "search"]);
      return sse("chatCompletions", { text: proof });
    }
    if (++parent === 1) return sse("chatCompletions", { calls: [
      { name: "task", id: "delegation", args: { op: "delegate", role: "context-reader", prompt: "Summarize the fixture." } },
    ] });
    assert.match(JSON.stringify(body.messages.find(m => m.tool_call_id === "delegation")), new RegExp(proof));
    return sse("chatCompletions", { text: completed });
  });
  t.after(() => server.close());
  const counts = { model: 0, tool: 0 };
  const result = await runSidecar(run(server.url, { session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false } }), {
    frame(event, { write }) {
      if (event.type === "storage") write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    },
  });
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(result.text, completed);
  assert.equal(server.requests.length, 3);
});

test("core memory search and read use host-scoped lookups while retaining the model call IDs", async t => {
  const id = "86bbfecf-1d4f-44ca-a64e-6285b6dc96ff";
  const path = "/memory/" + id + ".md";
  const marker = "MEMORY_FIXTURE_RESULT_410";
  const calls = [
    { id: "find-memory", name: "search", args: { path: "/memory/", text: "fixture", offset: 0 } },
    { id: "read-memory", name: "read", args: { path } },
  ];
  const server = await provider((_, step) => sse("chatCompletions", step <= calls.length
    ? { calls: [calls[step - 1]] } : { text: completed }));
  t.after(() => server.close());
  const counts = { model: 0, tool: 0 };
  const lookups = [];
  const result = await runSidecar(run(server.url, {
    desktopMemory: true, session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    assert.notEqual(event.type, "sandboxRequest");
    if (event.type !== "storage") return;
    const request = event.request;
    let value = null;
    if (request.op === "admit") value = ++counts[request.kind];
    if (request.op === "memorySnapshot") value = { text: "", revision: "fixture" };
    if (request.op === "directoryRules") value = "";
    if (request.op === "memorySearch") { value = { path, next: null }; lookups.push(request); }
    if (request.op === "memoryRead") { value = marker; lookups.push(request); }
    write({ storageResult: { id: event.id, value } });
  } });
  assert.equal(result.frames.at(-1).type, "done");
  assert.equal(result.text, completed);
  assert.ok(lookups.some(request => request.op === "memorySearch" && request.query === "fixture" && request.offset === 0));
  assert.ok(lookups.some(request => request.op === "memoryRead" && request.id === id));
  const final = server.requests.at(-1).body;
  assert.match(final.messages.find(m => m.tool_call_id === "read-memory").content, new RegExp(marker));
  assert.ok(final.messages.find(m => m.tool_calls?.some(c => c.id === "find-memory")).tool_calls
    .some(call => call.id === "find-memory" && call.function.name === "search"));
});

test("Bash and scripts pass explicit deadlines and let the host resolve an omitted deadline", async t => {
  const calls = [
    { id: "ordinary", name: "bash", args: { command: "printf ordinary", timeoutMs: 55000 } },
    { id: "script", name: "bash", args: { script: { path: "check.sh", interpreter: "bash", args: ["a b", "-x"] } } },
    { id: "long", name: "bash", args: { command: "printf lengthy", kind: "long", timeoutMs: 45000 } },
  ];
  const server = await provider((_, n) => sse("chatCompletions", n <= calls.length ? { calls: [calls[n - 1]] } : { text: completed }));
  t.after(() => server.close());
  const dispatched = [];
  const result = await runSidecar(run(server.url), { frame(event, { write }) {
    if (event.type !== "sandboxRequest") return;
    dispatched.push([event.name, event.arguments]);
    write({ sandboxResult: { id: event.id, output: '{"output":"ok","exitCode":0,"truncated":false}', isError: false } });
  } });
  assert.equal(result.frames.at(-1).type, "done");
  assert.deepEqual(dispatched, [
    ["execute", { operation: "run", command: "printf ordinary", timeoutMs: 55000, commandClass: "ordinary" }],
    ["run_script", { operation: "run", command: { runtime: "bash", file_path: "/project/check.sh", args: ["a b", "-x"] },
      commandClass: "ordinary" }],
    ["execute", { operation: "run", command: "printf lengthy", timeoutMs: 45000, commandClass: "long" }],
  ]);
});

for (const scenario of ["default", "corrected", "timeout", "ordinary-error", "different", "git-missing", "git-failed"]) {
  test("Bash starts in WSL and enforces the Git Bash fallback sequence: " + scenario, async t => {
    const eligible = !["timeout", "ordinary-error"].includes(scenario);
    const git = eligible && scenario !== "different";
    const native = scenario === "git-missing" || scenario === "git-failed";
    const second = scenario === "corrected" ? { command: "date -R", retryOf: "one" }
      : { command: scenario === "different" ? "pwd" : "date" };
    const calls = [
      ["early", { command: "Get-Date", runtime: "windows-powershell" }],
      ["one", { command: "date" }],
      ["premature", { command: "date", runtime: "git-bash", fallbackOf: "one" }],
      ["two", second],
      ["bypass", { command: "ver", runtime: "windows-cmd", fallbackOf: "two" }],
      ...(git ? [["git", scenario === "corrected" ? { command: "date -R", runtime: "git-bash", fallbackOf: "two" } : { command: "date" }]] : []),
      ...(native ? [["native", { command: "Get-Date", runtime: "windows-powershell", fallbackOf: "git" }]] : []),
      ["next", { command: "echo ok" }],
    ];
    const schemas = [];
    const server = await provider(({ body }, n) => {
      const fields = item("chatCompletions", body).find(tool => tool.name === "bash").parameters.properties;
      schemas.push([fields.runtime?.enum, "retryOf" in fields]);
      assert.doesNotMatch(body.messages[0].content, /directly from the first command/);
      const call = calls[n - 1];
      return sse("chatCompletions", call ? { calls: [{ id: call[0], name: "bash", args: call[1] }] } : { text: completed });
    });
    t.after(() => server.close());
    const shim = 'Object.defineProperty(process,"platform",{value:"win32"});';
    const command = [bundled[0], "--import", "data:text/javascript," + encodeURIComponent(shim), ...bundled.slice(1)];
    const counts = { model: 0, tool: 0 };
    const dispatched = [];
    const result = await runSidecar(run(server.url, {
      windowsShell: true, session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
    }), { command, frame(event, { write }) {
      if (event.type === "storage") write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
      if (event.type !== "sandboxRequest") return;
      const { callId, arguments: args } = event;
      dispatched.push([callId, args.operation, args.runtime, args.fallbackOf]);
      const missing = callId === "git" && scenario === "git-missing";
      const failure = ["one", "two"].includes(callId);
      const error = scenario === "timeout" ? "ai.task_shell_timeout" : "ai.task_runtime_unavailable";
      const receipt = failure ? (scenario === "ordinary-error" ? { output: "test failed", exitCode: 1 } :
        { output: error, error, notStarted: eligible, exitCode: 1 }) :
        { output: "ok", exitCode: callId === "git" && scenario === "git-failed" ? 127 : 0 };
      write({ sandboxResult: { id: event.id, output: missing ? "ai.windows_shell_unavailable: missing" :
        JSON.stringify({ ...receipt, truncated: false }), isError: missing } });
    } });
    assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.at(-1)));
    assert.deepEqual(dispatched, [
      ["one", "run", undefined, undefined], ["two", "run", undefined, undefined],
      ...(git ? [["git", "runWindows", "git-bash", "two"]] : []),
      ...(native ? [["native", "runWindows", "windows-powershell", "git"]] : []),
      ["next", "run", undefined, undefined],
    ]);
    assert.deepEqual(schemas[0], [undefined, false]);
    assert.deepEqual(schemas[2], [undefined, eligible]);
    assert.deepEqual(schemas[4][0], git ? ["wsl-bash", "git-bash"] : undefined);
    if (native) assert.ok(schemas[6][0].includes("windows-powershell"));
    assert.deepEqual(schemas.at(-1), [undefined, false]);
  });
}

test("the project gateway exposes only permitted contracts and routes to the original host tools", async t => {
  const actions = [
    { op: "describe", target: "git" },
    { op: "call", target: "git", input: { request: { action: "status" } } },
    { op: "describe", target: "changes" },
    { op: "call", target: "changes", input: { action: "begin" } },
    { op: "call", target: "changes", input: { action: "verify", command: "exit 7" } },
  ];
  const server = await provider(({ body }, n) => {
    const project = item("chatCompletions", body).find(tool => tool.name === "project");
    assert.deepEqual(project.parameters.properties.target.enum, ["git", "changes", "preview"]);
    assert.ok(!item("chatCompletions", body).some(tool => tool.name.startsWith("project_")));
    const last = body.messages.findLast(message => message.role === "tool");
    if (n === 2) assert.match(last.content, /configureIdentity/);
    if (n === 3) assert.match(last.content, /fixture-head/);
    if (n === 4) assert.match(last.content, /verify/);
    if (n === 5) assert.match(last.content, /staged/);
    if (n === 6) assert.match(last.content, /Verification exit code: 7/);
    return sse("chatCompletions", n <= actions.length ? {
      calls: [{ id: "operation-" + n, name: "project", args: actions[n - 1] }],
    } : { text: completed });
  });
  t.after(() => server.close());
  const actionsObserved = [];
  const counts = { model: 0, tool: 0 };
  const result = await runSidecar(run(server.url, {
    project: { ...localProject, git: { kind: "worktree", files: [] } },
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    }
    if (event.type !== "sandboxRequest") return;
    actionsObserved.push([event.name, event.callId, event.arguments.action ?? event.arguments.operation]);
    const output = event.name === "project_git" ? { head: "fixture-head" }
      : event.arguments.operation === "verifyEdit" ? { output: "check failed", exitCode: 7, truncated: false } : {};
    write({ sandboxResult: { id: event.id, output: JSON.stringify(output), isError: false } });
  } });
  assert.equal(result.text, completed, JSON.stringify(result.frames.at(-1)));
  assert.deepEqual(actionsObserved, [
    ["project_git", "operation-2", "status"],
    ["project_edit", "operation-4", "beginEdit"],
    ["project_edit", "operation-5", "verifyEdit"],
  ]);
  assert.equal(server.requests.length, 6);
});

test("optional capabilities are available by description without keywords in the user text", async t => {
  const server = await provider(({ body }, n) => {
    const tools = item("chatCompletions", body);
    assert.ok(!tools.some(tool => tool.name === "current_datetime" || tool.name === "render_chart" || tool.name === "render_ui"));
    assert.deepEqual(tools.find(tool => tool.name === "capability").parameters.properties.target.enum, ["schedule"]);
    const call = n === 1 ? { id: "contract", name: "capability", args: { op: "describe", target: "schedule" } }
      : n === 2 ? { id: "sched", name: "capability", args: { op: "call", target: "schedule", input: { prompt: "daily check", rule: { kind: "daily", time: "09:00" } } } }
      : undefined;
    if (n === 2) assert.match(body.messages.find(m => m.tool_call_id === "contract").content, /prompt/);
    if (n === 3) assert.match(body.messages.find(m => m.tool_call_id === "sched").content, /scheduled-ok/);
    return sse("chatCompletions", call ? { calls: [call] } : { text: completed });
  });
  t.after(() => server.close());
  const counts = { model: 0, tool: 0 };
  const result = await runSidecar(run(server.url, {
    scheduledRun: false,
    messages: [{ role: "user", content: "之后定期帮我复盘。" }],
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      write({ storageResult: { id: event.id, value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    }
    if (event.type === "sandboxRequest" && event.name === "create_scheduled_task") {
      write({ sandboxResult: { id: event.id, output: '{"status":"scheduled-ok"}', isError: false } });
    }
  } });
  assert.equal(result.text, completed, JSON.stringify(result.frames.at(-1)));
  assert.equal(server.requests.length, 3);
});

test("reordering pending plan items preserves active and verified work", async t => {
  const changes = [
    { add: ["active", "later", "prerequisite"] },
    { reorderPending: [3, 2] }, { complete: 1 }, { complete: 2 }, { complete: 3 },
  ];
  const server = await provider((_, n) => sse("chatCompletions", n <= changes.length ? {
    calls: [{ id: "plan-" + n, name: "plan", args: changes[n - 1] }],
  } : { text: completed }));
  t.after(() => server.close());
  const result = await runSidecar(run(server.url));
  assert.equal(result.text, completed, JSON.stringify(result.frames.at(-1)));
  const snapshots = result.frames.filter(frame => frame.type === "todoSnapshot");
  assert.ok(snapshots.some(frame => frame.todos.map(step => step.content).join(",") === "active,prerequisite,later"));
  assert.deepEqual(snapshots.at(-1)?.todos.map(step => step.status), ["completed", "completed", "completed"]);
});

test("concise conversation search returns a usable cursor and rejects it for project search", async t => {
  const cursor = { path: "/conversation/messages/3.txt", line: 8 };
  const args = { path: "/conversation/messages", text: "fixture" };
  const server = await provider((wire, step) => {
    if (step === 2) {
      const page = JSON.parse(wire.body.messages.find(message => message.tool_call_id === "page-1").content);
      assert.deepEqual(page.nextCursor, cursor);
    }
    const input = step === 1 ? args : step === 2 ? { ...args, cursor } : { ...args, path: "/project", cursor };
    return sse("chatCompletions", step < 4
      ? { calls: [{ id: "page-" + step, name: "search", args: input }] } : { text: completed });
  });
  t.after(() => server.close());
  const requests = [];
  const result = await runSidecar(run(server.url), { frame(event, { write }) {
    if (event.type !== "sandboxRequest") return;
    assert.equal(event.name, "grep");
    assert.equal(event.arguments.operation, "contextGrep");
    requests.push(event.arguments);
    const matches = [{ path: cursor.path, line: requests.length === 1 ? 1 : 9, text: proof }];
    const page = requests.length === 1 ? { matches, truncated: true, nextCursor: cursor } : { matches, truncated: false };
    write({ sandboxResult: { id: event.id, output: JSON.stringify(page), isError: false } });
  } });
  assert.equal(result.text, completed);
  assert.equal(requests.length, 2);
  assert.deepEqual(requests[1], { ...requests[0], cursor });
  assert.match(JSON.stringify(server.requests[3].body.messages), /Correct the field|conversation search/);
});

test("a built webpage is dispatched to the host preview operation", async t => {
  const server = await provider((_, step) => sse("chatCompletions", step === 1 ? {
    calls: [{ name: "project", id: "preview", args: {
      op: "call", target: "preview", input: { action: "open", path: "dist/index.html", assets: true },
    } }],
  } : { text: "The host verified the preview." }));
  t.after(() => server.close());
  const received = [];
  const counts = { model: 0, tool: 0 };
  const preview = { status: "ready", url: "http://127.0.0.1:49152/test-preview/" };
  const result = await runSidecar(run(server.url, {
    session: { thread: crypto.randomUUID(), task: crypto.randomUUID(), resume: false },
  }), { frame(event, { write }) {
    if (event.type === "storage") {
      write({ storageResult: { id: event.id,
        value: event.request.op === "admit" ? ++counts[event.request.kind] : null } });
    } else if (event.type === "sandboxRequest") {
      received.push([event.name, event.arguments]);
      write({ sandboxResult: { id: event.id, output: JSON.stringify(preview), isError: false } });
    }
  } });
  assert.equal(result.frames.at(-1)?.type, "done", JSON.stringify(result.frames.at(-1)));
  assert.deepEqual(received, [["web_preview", { operation: "open", path: "dist/index.html", assets: true }]]);
  assert.ok(JSON.stringify(server.requests[1].body).includes(preview.url));
});
