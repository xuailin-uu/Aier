import { convertToOpenAITool } from "@langchain/core/utils/function_calling";
import { AIMessage, ToolMessage, type BaseMessage } from "@langchain/core/messages";
import { tool } from "langchain";
import { z } from "zod";
import { describeMcpManagement } from "./mcp-management.js";
import type { Configuration, RunControl } from "./protocol.js";
import { currentToolId, wslPath } from "./sandbox.js";
import { evidenceReadTarget } from "./tools.js";

const text = z.string();
const offset = z.int().nonnegative();
const object = z.record(z.string(), z.unknown());
const historyCursor = z.strictObject({ path: text, line: offset });
const runtime = z.enum(["wsl-bash", "git-bash", "windows-cmd", "windows-powershell", "windows-pwsh"]);
const commandClass = z.enum(["long", "download", "proxy"]);
const archivedMcpPrefix = "Full MCP result saved. Read pages with read_evidence ";
const option = z.strictObject({
  question: text, options: z.array(text), details: z.array(text).optional(), recommendedIndex: offset.optional(),
});
const projectTarget = z.enum(["git", "changes", "preview"]);
const capabilityTarget = z.enum(["schedule"]);
const revealedTools = {
  project: { contract: "describe_project", toolNames: { git: "project_git", changes: "project_edit", preview: "web_preview" } },
  capability: { contract: "describe_capability", toolNames: {
    schedule: "create_scheduled_task",
  } },
} as const;
const operationSchema = { op: z.enum(["describe", "call"]), input: object.optional() };
const schemas = {
  read: z.strictObject({ path: text, offset: offset.optional(), count: z.int().positive().optional(),
    entry: text.optional(), target: evidenceReadTarget.optional() }),
  search: z.strictObject({ path: text.optional(), pattern: text.optional(), text: text.optional(), offset: offset.optional(),
    cursor: historyCursor.optional() }),
  write: z.strictObject({ path: text, content: text }),
  edit: z.strictObject({ path: text, oldText: text.min(1), newText: text }),
  bash: z.strictObject({
    command: text.optional(),
    script: z.strictObject({ path: text, interpreter: z.enum(["python", "node", "bash"]), args: z.array(text).optional() }).optional(),
    runtime: runtime.optional(), cwd: text.optional(), timeoutMs: z.int().positive().optional(),
    kind: commandClass.optional(), retryOf: text.optional(), fallbackOf: text.optional(),
  }),
  plan: z.strictObject({ add: z.array(text).min(1).optional(), complete: z.int().positive().optional(),
    reorderPending: z.array(z.int().positive()).min(2).optional() }),
  skill: z.strictObject({ op: z.enum(["find", "describe", "activate", "read", "run", "browse", "status", "cancel",
    "install", "check", "update", "remove", "doctor", "reload", "deviceLogin"]),
    id: text.optional(), query: text.optional(), input: object.optional() }),
  mcp: z.strictObject({ op: z.enum(["find", "describe", "call", "manage"]), query: text.optional(), id: text.optional(), input: object.optional(), offset: offset.optional() }),
  project: z.strictObject({ ...operationSchema, target: projectTarget }),
  capability: z.strictObject({ ...operationSchema, target: capabilityTarget }),
  ask_user: z.strictObject({ questions: z.array(option) }),
  task: z.strictObject({ op: z.enum(["delegate", "start", "collect", "cancel"]),
    name: text.trim().min(1).optional(), description: text.trim().min(1).optional(),
    prompt: text.optional(), role: z.enum(["context-reader", "researcher", "verifier", "general-purpose"]).optional(),
    capability: z.enum(["search", "download", "evidence", "command"]).optional(), input: object.optional(), handle: text.optional(),
    completeTodo: text.min(1).optional(), independent: z.literal(true).optional(), waitMs: z.int().min(0).max(360_000).optional() }),
};
type Name = keyof typeof schemas;
const descriptions: Record<Name, string> = {
  read: "Read a file, attachment or receipt. Offset and count use lines for text and bytes for receipts. For saved receipts, target can read to the end, to an end byte or to a literal match.",
  search: "List a directory, match file globs or find literal text. Continue a /conversation text search with its nextCursor and the same path and query.",
  write: "Write complete file contents.",
  edit: "Replace one exact occurrence in a file.",
  bash: "Run a command or script in WSL Bash. Omit timeoutMs to use the configured command deadline.",
  plan: "Append steps, complete the first open step, or reorder all not-yet-started steps by one-based ID. Keep prerequisites before dependent work.",
  skill: "Find or use a Skill by ID. Read a resource via input action=read, id and path. Activation does not install a shell command. Install with input source, name and scope when requested.",
  mcp: "Search, load or call selected MCP tools (all selected MCP servers are indexed here). Describe manage_mcp for installation and settings actions.",
  project: "Describe or use the selected project's available operations, including preview for live HTML or an isolated Chromium check. Read the operation schema first.",
  capability: "Find the input contract and use the scheduling tool.",
  ask_user: "Ask the user to choose before continuing.",
  task: "Delegate read-only work or start a background job. A command job runs offline in WSL. With existing project write authorization, set input.verify to validate a staged edit before publishing. completeTodo binds a todo to proof. Set independent:true only for an evidence job without prerequisites. Collect with waitMs:0 to poll, or cancel by handle.",
};

const routes: Record<Name, readonly string[]> = {
  read: ["read_file", "read_evidence", "extract_archive"],
  search: ["ls", "glob", "grep"], write: ["write_file"], edit: ["edit_file"],
  bash: ["execute", "run_script"], plan: ["write_todos"], skill: ["skills"], mcp: ["lookup_mcp"],
  project: [revealedTools.project.contract], capability: [revealedTools.capability.contract],
  ask_user: ["ask_user_question"], task: ["task", "background_task"],
};

const declarations = (Object.keys(routes) as Name[]).map(name => {
  const { $schema: _dialect, ...parameters } = z.toJSONSchema(schemas[name]);
  return { type: "function" as const, function: { name, description: descriptions[name], parameters } };
});

export function coreTools(available: ReadonlySet<string>, windowsShell: boolean | "retry" | "git-bash" | "native" = false, memory = false) {
  // The pinned SDK prevents replacing an executable tool in wrapModelCall.
  // Provider definitions carry no invoker. Validated calls use the original graph tools.
  return declarations.filter(definition => routes[definition.function.name].some(route => available.has(route)))
    .map(definition => {
      const { name, parameters } = definition.function;
      const properties = { ...parameters.properties };
      if (name === "task" && !available.has("task")) {
        properties.op = {type: "string", enum: ["start", "collect", "cancel"]};
        for (const key of ["name","description","role","prompt"]) delete properties[key];
        return { ...definition, function: { ...definition.function,
          description: "Start, collect, or cancel a background job. Use waitMs:0 to poll. A command job runs offline in WSL. Only verify authorized edits.",
          parameters: { ...parameters, properties } } };
      }
      if (name === "read" && !available.has("extract_archive")) delete properties.entry;
      if (name === "read" && !available.has("read_evidence")) delete properties.target;
      if (name === "search" && !memory) delete properties.offset;
      if (name === "mcp" && !available.has("manage_mcp")) {
        properties.op = { type: "string", enum: ["find", "describe", "call"] };
        return { ...definition, function: { ...definition.function,
          description: "Search, load or call any selected MCP tool (all selected MCP servers are indexed here).", parameters: { ...parameters, properties } } };
      }
      if (name === "project" || name === "capability") {
        const targets = Object.entries(revealedTools[name].toolNames)
          .filter(([, tool]) => available.has(tool)).map(([target]) => target);
        properties.target = { type: "string", enum: targets };
      }
      if (name === "bash") {
        if (!available.has("run_script")) delete properties.script;
        if (windowsShell !== "retry") delete properties.retryOf;
        if (!windowsShell || windowsShell === "retry") {
          delete properties.cwd;
          delete properties.runtime;
          delete properties.fallbackOf;
        } else if (windowsShell === "git-bash") {
          properties.runtime = { type: "string", enum: ["wsl-bash", "git-bash"] };
          return { ...definition, function: { ...definition.function,
            description: "Use installed Git Bash for the failed step with fallbackOf. Use Git Bash drive paths and a Windows cwd. New steps start in WSL.",
            parameters: { ...parameters, properties } } };
        } else if (windowsShell === "native") {
          properties.runtime = { type: "string", enum: ["wsl-bash", "windows-cmd", "windows-powershell", "windows-pwsh"] };
        }
      }
      return { ...definition, function: { ...definition.function, parameters: { ...parameters, properties } } };
    });
}

type Step = { content: string; status: "pending" | "in_progress" | "completed" };
type Call = NonNullable<AIMessage["tool_calls"]>[number];
type Route = Pick<Call, "name" | "args">;
const route = (name: string, args: Record<string, unknown>): Route => (
  { name, args: Object.fromEntries(Object.entries(args).filter(([, value]) => value !== undefined)) });
const error = (field: string, notice: string) => field + ": " + notice;

export function expandCore(name: string, args: Record<string, unknown>, options: {
  available: ReadonlySet<string>; project: boolean; plan: readonly Step[]; mcp: Configuration["mcpTools"]; reader: boolean; memory: boolean; gitFallback?: { id: string; command: string };
}): Route | string {
  const { available, project, plan, mcp, reader, memory } = options;
  const scoped = (path: string) => {
    const normalized = wslPath(path);
    return normalized.startsWith("/") ? normalized : (project ? "/project/" : "/work/") + normalized;
  };
  const select = (internal: string, input: Record<string, unknown>) => available.has(internal)
    ? route(internal, input) : error("operation", "Unavailable in this task.");
  if (!Object.hasOwn(schemas, name)) return select(name, args);
  const parsed = schemas[name as Name].safeParse(args);
  if (!parsed.success) {
    const issue = parsed.error.issues[0];
    return error(issue?.path.length ? issue.path.join(".") : "arguments", "Check the field and its declared type.");
  }
  switch (name) {
    case "read": {
      const { path, offset, count, entry, target } = schemas.read.parse(parsed.data);
      const evidence = /^\/conversation\/evidence\/([0-9a-f-]{36})\/((?:[0-9a-f]{2})+)\.txt$/i.exec(path);
      if (target && !evidence) return error("target", "Requires a saved receipt reference.");
      if (path.startsWith("attachment:")) {
        if (count !== undefined) return error("count", "Follow the archive continuation offset.");
        return select("extract_archive", { attachmentId: path.slice("attachment:".length), entry, offset });
      }
      if (entry !== undefined) return error("entry", "Requires an attachment reference.");
      if (evidence) {
        return select("read_evidence", { source: evidence[1], call: Buffer.from(evidence[2], "hex").toString("utf8"),
          offset: offset ?? 0, limit: count, target });
      }
      return select("read_file", { file_path: scoped(path), offset, limit: count });
    }
    case "search": {
      const { path, pattern, text, offset, cursor } = schemas.search.parse(parsed.data);
      const directory = path === undefined ? undefined : scoped(path);
      const history = directory === "/conversation" || directory?.startsWith("/conversation/");
      if (cursor && (!history || text === undefined || offset !== undefined)) {
        return error("cursor", "Use nextCursor with the same conversation search path and literal query.");
      }
      if ((directory === "/memory" || directory === "/memory/") && memory && text !== undefined && pattern === undefined) {
        return select("grep", { pattern: text, path: "/memory", offset });
      }
      if (offset !== undefined) return error("offset", "Available only for a memory search continuation.");
      if (text !== undefined) return select("grep", { pattern: text, glob: pattern, path: directory, cursor });
      if (pattern !== undefined) return select("glob", { pattern, path: directory });
      return select("ls", { path: directory ?? (project ? "/project" : "/work") });
    }
    case "write": {
      const { path, content } = schemas.write.parse(parsed.data);
      return select("write_file", { file_path: scoped(path), content });
    }
    case "edit": {
      const { path, oldText, newText } = schemas.edit.parse(parsed.data);
      return select("edit_file", { file_path: scoped(path), old_string: oldText, new_string: newText });
    }
    case "bash": {
      const { command, script, cwd, timeoutMs, kind, retryOf, ...shell } = schemas.bash.parse(parsed.data);
      let { runtime, fallbackOf } = shell;
      const git = options.gitFallback;
      if (git && !script && !runtime && !retryOf && (fallbackOf === git.id || command === git.command)) {
        runtime = "git-bash";
        fallbackOf ??= git.id;
      }
      if (script && retryOf === undefined && command === undefined && runtime === undefined && cwd === undefined && fallbackOf === undefined) {
        return select("run_script", { file_path: scoped(script.path), runtime: script.interpreter, args: script.args,
          timeoutMs, commandClass: kind ?? "ordinary" });
      }
      if (script || !command?.trim()) return error("command", "Supply one Bash command or script.");
      const windows = runtime !== undefined && runtime !== "wsl-bash";
      if (windows && (!fallbackOf || retryOf)) return error("fallbackOf", "Use the latest eligible fallback ID. retryOf is only for a corrected WSL retry.");
      if (!windows && (cwd !== undefined || fallbackOf !== undefined)) {
        return error("cwd", "Use cd in Bash. cwd and fallbackOf apply only to Windows commands.");
      }
      return select("execute", { command, runtime, cwd, timeoutMs, commandClass: kind ?? "ordinary", retryOf, fallbackOf });
    }
    case "plan": {
      const { add, complete, reorderPending } = schemas.plan.parse(parsed.data);
      const first = plan.findIndex(item => item.status !== "completed");
      if (reorderPending !== undefined) {
        const pending = plan.flatMap((step, i) => i > first && step.status === "pending" ? [i + 1] : []);
        if (add || complete !== undefined || first < 0 || reorderPending.length !== pending.length
            || new Set(reorderPending).size !== pending.length || !reorderPending.every(id => pending.includes(id))) {
          return error("reorderPending", "Give every pending ID once. Keep the active and completed steps in place.");
        }
        const reordered = new Map(pending.map((id, i) => [id, plan[reorderPending[i] - 1]]));
        return select("write_todos", { todos: plan.map((step, i) => reordered.get(i + 1) ?? step) });
      }
      if (add && complete === undefined) {
        return select("write_todos", { todos: [...plan, ...add.map((content, i) => ({
          content, status: first < 0 && i === 0 ? "in_progress" : "pending",
        }))] });
      }
      if (!add && first >= 0 && complete === first + 1) {
        const nextOpen = plan.findIndex((step, i) => i > first && step.status !== "completed");
        return select("write_todos", { todos: plan.map((step, i) => ({ ...step,
          status: i === first ? "completed" : i === nextOpen ? "in_progress" : step.status,
        })) });
      }
      return error("complete", "Append steps or complete the first open step by its one-based ID.");
    }
    case "skill": {
      const { op, id, query, input } = schemas.skill.parse(parsed.data);
      if (reader) {
        if (op !== "read" || !id || !input) return error("op", "Read an assigned skill resource by ID and path.");
        return select("skills", { ...input, action: "read", id });
      }
      if (op === "find" && id === undefined) {
        return select("skills", { request: { ...input, ...(query ? { action: "search", query } : { action: "list" }) } });
      }
      if (op === "status" || op === "cancel") return select("skills", { request: { action: op, taskId: id } });
      if (query === undefined && id === undefined &&
        ["install", "check", "update", "remove", "doctor", "reload", "deviceLogin"].includes(op)) {
        return select("skills", { request: { ...input, action: op } });
      }
      if (!id) return error("id", "Supply the exact skill ID.");
      const action = op === "describe" ? "inspect" : op;
      if (query !== undefined || ((op === "describe" || op === "activate") && input !== undefined)) {
        return error("input", "Use only the fields belonging to the selected operation.");
      }
      return select("skills", { request: { ...input, action, id } });
    }
    case "mcp": {
      const { op, id, query, input, offset } = schemas.mcp.parse(parsed.data);
      if (op === "find" && id === undefined && input === undefined) return select("lookup_mcp", { query, offset });
      if (op === "describe" && id && query === undefined && input === undefined && offset === undefined) return select("lookup_mcp", { id });
      if (op === "call" && id && query === undefined && offset === undefined && mcp.some(def => def.name === id)) {
        return available.has(id) ? select(id, input ?? {}) : select("selected_mcp", { request: { target: id, input: input ?? {} } });
      }
      if (op === "manage" && input && query === undefined && id === undefined && offset === undefined) {
        return select("manage_mcp", { request: input });
      }
      return error("id", "Find a selected tool or supply its exact ID and input.");
    }
    case "project":
    case "capability": {
      const { op, target, input } = schemas[name].parse(parsed.data);
      const { contract, toolNames } = revealedTools[name];
      const internal = Object.entries(toolNames).find(([key]) => key === target)?.[1];
      if (!internal || !available.has(internal)) return error("target", "Unavailable in this task.");
      if (op === "describe" && input === undefined) return select(contract, { target });
      if (op === "call" && input) return select(internal, input);
      return error("input", "Describe without input or call with the input object from the operation schema.");
    }
    case "ask_user": {
      const { questions } = schemas.ask_user.parse(parsed.data);
      if (questions.some(q => q.details && q.details.length !== q.options.length)) return error("details", "Match the options in order.");
      return select("ask_user_question", { questions: questions.map(q => ({
        question: q.question, options: q.options.map((label, i) => ({ label, description: q.details?.[i] })),
        recommendedIndex: q.recommendedIndex,
      })) });
    }
    case "task": {
      const { op, name: title, description, prompt, role, capability, input, handle, completeTodo, independent, waitMs } = schemas.task.parse(parsed.data);
      if ((title || description) && (op !== "delegate" || !title || !description)) return error("name", "Supply both title and description only for delegation.");
      if (op === "delegate" && prompt && role && capability === undefined && input === undefined && handle === undefined && completeTodo === undefined && independent === undefined && waitMs === undefined) {
        return select("task", { subagent_type: role, description: prompt, ...(title && {name: title, summary: description}) });
      }
      if (op === "start" && capability && input && prompt === undefined && role === undefined && handle === undefined && waitMs === undefined) {
        return select("background_task", { action: "start", job: { ...input, kind: capability }, completeTodo, independent });
      }
      if ((op === "collect" || op === "cancel" && waitMs === undefined) && handle && prompt === undefined && role === undefined &&
          capability === undefined && input === undefined && completeTodo === undefined && independent === undefined) return select("background_task", { action: op, handle, waitMs });
      return error("op", "Select delegate with role and prompt, start with capability and input, or collect/cancel with a handle.");
    }
  }
  return error("arguments", "Unknown tool.");
}

export function coreRejectionTarget(name: string, available: ReadonlySet<string>) {
  return Object.hasOwn(routes, name) ? routes[name as Name].find(tool => available.has(tool))
    : available.has(name) ? name : undefined;
}

export function describeCoreTools(family: keyof typeof revealedTools,
  registered: readonly Parameters<typeof convertToOpenAITool>[0][]) {
  const { contract, toolNames } = revealedTools[family];
  const targets = Object.entries(toolNames);
  const definitions = registered.map(definition => convertToOpenAITool(definition).function);
  return tool(({ target }) => {
    const name = targets.find(([key]) => key === target)?.[1];
    const definition = definitions.find(item => item.name === name);
    return definition ? JSON.stringify({ description: definition.description, input: definition.parameters })
      : "The requested operation is unavailable.";
  }, {
    name: contract,
    description: "Read the existing input contract for an available operation.",
    schema: z.strictObject({ target: family === "project" ? projectTarget : capabilityTarget }),
  });
}

export function mcpServerName(def: Configuration["mcpTools"][number]) {
  if (def.serviceName?.trim()) return def.serviceName.trim();
  const match = /^mcp__(.+?)__/.exec(def.name);
  return match ? match[1] : def.name;
}

export function mcpToolLabel(def: Configuration["mcpTools"][number]) {
  if (def.toolName?.trim()) return def.toolName.trim();
  const match = /^mcp__.+?__(.+)$/.exec(def.name);
  return match ? match[1] : def.name;
}

// Compact Codex/Claude-style directory index placed in the system prompt so the model
// knows every selected MCP server exists without paying upfront JSON schema tokens.
export function mcpCatalogSummary(definitions: Configuration["mcpTools"], maxBytes = 4096) {
  if (!definitions.length) return "";
  const grouped = new Map<string, string[]>();
  for (const def of definitions) {
    const server = mcpServerName(def);
    const list = grouped.get(server) ?? [];
    list.push(mcpToolLabel(def));
    grouped.set(server, list);
  }
  const header = `Selected MCP servers (${grouped.size} servers, ${definitions.length} tools — all indexed via mcp find/describe):`;
  const lines = [header];
  let usedBytes = Buffer.byteLength(header);
  const fullEntries = [...grouped.entries()].sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0);
  let truncatedServers = 0;
  for (const [server, tools] of fullEntries) {
    const sortedTools = [...tools].sort((a, b) => a < b ? -1 : a > b ? 1 : 0);
    const fullLine = `- ${server} (${sortedTools.length}): ${sortedTools.join(", ")}`;
    const compactLine = `- ${server} (${sortedTools.length} tools)`;
    const line = Buffer.byteLength(fullLine) + usedBytes + 1 <= maxBytes ? fullLine : compactLine;
    if (Buffer.byteLength(line) + usedBytes + 1 > maxBytes) {
      truncatedServers++;
      continue;
    }
    lines.push(line);
    usedBytes += Buffer.byteLength(line) + 1;
  }
  if (truncatedServers > 0) {
    lines.push(`- ... +${truncatedServers} more servers (use mcp find with query or offset to browse all ${definitions.length} tools)`);
  }
  return lines.join("\n");
}

// Dynamically loaded MCP tool declarations appended at the tail of tools[]
// (preserving prompt caching prefix, compatible across all four API formats).
export function dynamicMcpDeclarations(
  definitions: Configuration["mcpTools"],
  loadedIds: ReadonlySet<string>,
  resolvedSchemas: ReadonlyMap<string, Record<string, unknown>>,
) {
  if (!loadedIds.size) return [];
  const byName = new Map(definitions.map(def => [def.name, def]));
  const result: Array<{ type: "function"; function: { name: string; description: string; parameters: Record<string, unknown> } }> = [];
  for (const id of loadedIds) {
    const def = byName.get(id);
    if (!def) continue;
    const schema = resolvedSchemas.get(id) ?? (!def.deferred ? def.inputSchema : undefined);
    if (!schema) continue;
    const server = mcpServerName(def);
    const label = mcpToolLabel(def);
    const prefix = server && label ? `[${server}] ` : "";
    result.push({
      type: "function",
      function: {
        name: def.name,
        description: prefix + (def.description || label),
        parameters: schema,
      },
    });
  }
  return result;
}

export type McpDirectoryOptions = {
  resolvedSchemas?: Map<string, Record<string, unknown>>;
  onLoad?: (ids: readonly string[]) => void;
};

export function mcpDirectory(
  definitions: Configuration["mcpTools"],
  management: boolean,
  control: RunControl,
  options?: McpDirectoryOptions,
) {
  const formatEntry = (def: Configuration["mcpTools"][number]) => ({
    id: def.name,
    ...(def.serviceName ? { service: def.serviceName } : {}),
    ...(def.toolName ? { tool: def.toolName } : {}),
    description: def.description,
  });
  return tool(async ({ query, id, offset }) => {
    if (management && (id === "manage_mcp" || id?.startsWith("manage_mcp."))) {
      return JSON.stringify(describeMcpManagement(id.split(".")[1]));
    }
    const term = query?.trim().toLowerCase();
    const words = term
      ?.replace(/(?:网页|网络|联网)搜索/g, "web search")
      .replace(/(?:抓取|提取|网页正文)/g, "extract fetch")
      .replace(/(?:文档查询|查文档|代码文档)/g, "docs library")
      .match(/[\p{L}\p{N}]+/gu) ?? [];
    const scored = definitions.flatMap(def => {
      if (id !== undefined) return def.name === id ? [{ def, score: 10 }] : [];
      if (!term) return [{ def, score: 1 }];
      const idText = (def.name + " " + (def.toolName ?? "") + " " + (def.serviceName ?? "")).toLowerCase();
      const fullText = (idText + " " + def.description).toLowerCase();
      if (idText.includes(term)) return [{ def, score: 4 }];
      if (fullText.includes(term)) return [{ def, score: 3 }];
      const idWords = new Set(idText.match(/[\p{L}\p{N}]+/gu));
      const allWords = new Set(fullText.match(/[\p{L}\p{N}]+/gu));
      if (words.length > 0 && words.every(word => allWords.has(word))) {
        return [{ def, score: words.every(word => idWords.has(word)) ? 2 : 1 }];
      }
      if (words.length > 1 && words.some(word => word.length >= 2 && idWords.has(word))) {
        return [{ def, score: 0.5 }];
      }
      return [];
    }).sort((a, b) => b.score - a.score || (a.def.name < b.def.name ? -1 : a.def.name > b.def.name ? 1 : 0));
    const matches = scored.map(item => item.def);
    if (id && matches[0]) {
      let schema: Record<string, unknown> | undefined = options?.resolvedSchemas?.get(id);
      if (!schema) {
        if (matches[0].deferred) {
          const reply = await control.callSandbox("lookup_mcp", currentToolId(), { tool: id });
          if (reply.isError) return reply.output;
          schema = z.record(z.string(), z.unknown()).parse(JSON.parse(reply.output));
          options?.resolvedSchemas?.set(id, schema);
        } else {
          schema = matches[0].inputSchema;
        }
      }
      options?.onLoad?.([id]);
      return JSON.stringify([{ ...formatEntry(matches[0]), input: schema, loaded: true }]);
    }
    const start = offset ?? 0;
    const pageDefs = matches.slice(start, start + 16);
    // Automatically promote matched non-deferred tools on targeted queries (Claude Code ToolSearch semantics).
    if (term && pageDefs.length) {
      const promotable = pageDefs.filter(def => !def.deferred || options?.resolvedSchemas?.has(def.name)).map(def => def.name);
      if (promotable.length) options?.onLoad?.(promotable);
    }
    const page = pageDefs.map(def => ({
      ...formatEntry(def),
      ...((matches.length === 1 && !def.deferred) ? { input: def.inputSchema } : {}),
      ...(options?.resolvedSchemas?.has(def.name) ? { input: options.resolvedSchemas.get(def.name) } : {}),
      ...(def.deferred && !options?.resolvedSchemas?.has(def.name) ? { deferred: true } : {}),
    }));
    if (matches.length > page.length || offset !== undefined) {
      return JSON.stringify({ tools: page, nextOffset: start + page.length < matches.length ? start + page.length : null });
    }
    return JSON.stringify(page);
  }, {
    name: "lookup_mcp",
    description: "Search all selected MCP tools by keyword or server name, continue with nextOffset, or supply an exact ID to load its full input schema.",
    schema: z.strictObject({ query: text.optional(), id: text.optional(), offset: offset.optional() }),
  });
}

export function coreMcpEvidence(content: string, task: string, call: string) {
  if (!content.startsWith(archivedMcpPrefix)) return content;
  try {
    const reference = JSON.parse(content.slice(archivedMcpPrefix.length));
    if (reference?.source === task && reference.call === call) {
      const path = "/conversation/evidence/" + task + "/" + Buffer.from(call).toString("hex") + ".txt";
      return "read " + JSON.stringify({ path, offset: 0, count: 2048 }) + "\nFull MCP result saved. Continue from the returned next offset.";
    }
  } catch {
    // A non-reference reply stays exactly as returned by the service.
  }
  return content;
}

const originalCalls = "desktopCoreCalls";

export function omitCoreArguments(metadata: Record<string, unknown>, ids: ReadonlySet<string>) {
  const calls = metadata[originalCalls];
  if (Array.isArray(calls)) {
    metadata[originalCalls] = calls.map((call: Call) => call.id && ids.has(call.id) ? { ...call, args: {} } : call);
  }
}

export function rememberCoreCalls(response: AIMessage, calls: Call[]) {
  response.response_metadata[originalCalls] = response.tool_calls;
  response.tool_calls = calls;
}

export function coreHistory(messages: BaseMessage[]) {
  const names = new Map<string, string>();
  return messages.map(message => {
    if (AIMessage.isInstance(message)) {
      const original = message.response_metadata[originalCalls];
      if (!Array.isArray(original)) return message;
      const currentIds = new Set(message.tool_calls?.map(call => call.id));
      const calls = original.filter((call: Call) => currentIds.has(call.id));
      for (const call of calls) if (call.id) names.set(call.id, call.name);
      const { [originalCalls]: _internal, ...responseMetadata } = message.response_metadata;
      return new AIMessage({ ...message, response_metadata: responseMetadata, tool_calls: calls });
    }
    if (ToolMessage.isInstance(message)) {
      const name = names.get(message.tool_call_id);
      if (name) return new ToolMessage({ ...message, name });
    }
    return message;
  });
}
