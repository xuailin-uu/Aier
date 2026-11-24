import { tool } from "langchain";
import { ToolMessage, type BaseMessage } from "@langchain/core/messages";
import { z } from "zod";
import { AgentFailure, type Configuration, type RunControl, TOOL_RETRY } from "./protocol.js";

// The fetch contract is reserved for the host implementation in T06.
// Only executable tools returned by registerTools are advertised to the model.
export const webFetchToolInput = z.strictObject({
  url: z.url().describe("The URL to fetch content from"),
  prompt: z.string().describe("The prompt to run on the fetched content"),
});

export function currentDatetime(timezone = "Asia/Shanghai", now = new Date()) {
  try {
    if (!timezone || /^[+-]/.test(timezone)) throw new RangeError();
    const parts = new Intl.DateTimeFormat("en-US", { timeZone: timezone, hourCycle: "h23", weekday: "long",
      year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit",
      fractionalSecondDigits: 3, timeZoneName: "longOffset" }).formatToParts(now);
    const p = Object.fromEntries(parts.map(part => [part.type, part.value]));
    const offset = p.timeZoneName === "GMT" ? "+00:00" : p.timeZoneName.slice(3);
    return { timezone, iso8601: p.year + "-" + p.month + "-" + p.day + "T" + p.hour + ":" + p.minute + ":" +
      p.second + "." + p.fractionalSecond + offset, weekday: p.weekday, unixSeconds: Math.floor(now.getTime() / 1000) };
  } catch {
    return { error: "invalid_timezone", message: "Use an IANA timezone such as UTC" };
  }
}

export function registerTools(definitions: Configuration["mcpTools"], timezoneDefault: string | null, control: RunControl) {
  const clock = tool(({ timezone }) => JSON.stringify(currentDatetime(timezone)), {
    name: "current_datetime", description: "Query the current date and time in an IANA timezone. Use for current time/date questions.",
    schema: z.strictObject({ timezone: z.string().max(64).default(timezoneDefault ?? "Asia/Shanghai") }),
  });
  const names = new Set<string>([clock.name]);
  const sorted = [...definitions].sort((left, right) => left.name < right.name ? -1 : left.name > right.name ? 1 : 0);
  const remote = sorted.map(def => {
    if (names.has(def.name)) throw new AgentFailure("ai.agent_protocol_error");
    names.add(def.name);
    return tool(async (args, context) => {
      if (!args || typeof args !== "object" || Array.isArray(args)) throw new AgentFailure("ai.agent_tool_arguments_invalid");
      const result = await control.callMcp(def.name, Object.fromEntries(Object.entries(args)), context.toolCall?.id ?? "");
      let content = result.output;
      if (result.isError && content.startsWith("mcp_plugin.tool_result_too_large:")) content += "\n" + TOOL_RETRY;
      return new ToolMessage({ tool_call_id: context.toolCall?.id ?? "", name: def.name,
        content, status: result.isError ? "error" : "success" });
    }, { name: def.name, description: def.description, schema: def.inputSchema });
  });
  if (remote.length < 31) return [clock, ...remote];

  // Reserve one of the 32 registrations for write_todos. At capacity expose the last
  // two selected tools through one schema, while retaining their host-validated names.
  const overflow = sorted.slice(29);
  const variants = overflow.map(def => ({
    type: "object", properties: { target: { type: "string", enum: [def.name] }, input: def.inputSchema },
    required: ["target", "input"], additionalProperties: false,
  }));
  const dispatch = tool(async (args, context) => {
    const { request: parsed } = z.strictObject({ request: z.strictObject({ target: z.string(), input: z.record(z.string(), z.unknown()) }) }).parse(args);
    if (!overflow.some(def => def.name === parsed.target)) throw new AgentFailure("ai.agent_tool_not_allowed");
    const result = await control.callMcp(parsed.target, parsed.input, context.toolCall?.id ?? "");
    const advice = result.isError && result.output.startsWith("mcp_plugin.tool_result_too_large:") ? "\n" + TOOL_RETRY : "";
    return new ToolMessage({ tool_call_id: context.toolCall?.id ?? "", name: "selected_mcp",
      content: result.output + advice, status: result.isError ? "error" : "success" });
  }, { name: "selected_mcp", description: overflow.map(def => def.name + ": " + def.description).join("\n"),
    schema: { type: "object", properties: { request: { anyOf: variants } }, required: ["request"], additionalProperties: false } });
  return [clock, ...remote.slice(0, 29), dispatch];
}

function bytes(message: BaseMessage) {
  return Buffer.byteLength(typeof message.content === "string" ? message.content : JSON.stringify(message.content));
}

export function fitMessages(history: BaseMessage[], budget: number) {
  let messages = history.slice();
  const sizes = messages.map(bytes);
  let total = sizes.reduce((sum, n) => sum + n, 0);
  let start = 0;
  while (Math.floor(total / 2) > budget) {
    const first = messages.findIndex((m, i) => i >= start && m.type === "human");
    const next = messages.findIndex((m, i) => i > first && m.type === "human");
    if (next < 0) break;
    for (; start < next; start++) total -= sizes[start];
  }
  messages = messages.slice(start);
  const candidates = messages.map((m, i) => ({ m, i, n: sizes[start + i] }))
    .filter(item => ToolMessage.isInstance(item.m) && item.n > Buffer.byteLength(TOOL_RETRY)).sort((a, b) => b.n - a.n);
  for (const { m, i, n } of candidates) {
    if (Math.floor(total / 2) <= budget) break;
    if (ToolMessage.isInstance(m)) {
      messages[i] = new ToolMessage({ tool_call_id: m.tool_call_id, name: m.name, content: TOOL_RETRY, status: "error" });
      total -= n - Buffer.byteLength(TOOL_RETRY);
    }
  }
  if (Math.floor(total / 2) > budget) throw new AgentFailure("ai.context_length_exceeded");
  return messages;
}
