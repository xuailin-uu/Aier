import { AIMessage } from "@langchain/core/messages";
import { omitCoreArguments } from "./core-tools.js";
import { Validator } from "@langchain/core/utils/json_schema";
import { interopSafeParseAsync, isInteropZodSchema } from "@langchain/core/utils/types";

// Never interpolate SDK error messages, raw JSON, enum options or free-form
// values into the repair prompt. These can contain credentials or instructions.
function fieldDetail(args: Record<string, unknown>, path: unknown[], rule: string, expected?: unknown) {
  let value: unknown = args;
  const fields: string[] = [];
  for (const key of path) {
    if (typeof key !== "string" && typeof key !== "number") break;
    fields.push(/^[a-zA-Z0-9_-]+$/.test(String(key)) ? String(key) : "*");
    value = value && typeof value === "object" && Object.hasOwn(value, key)
      ? (value as Record<string, unknown>)[key] : undefined;
  }
  const actual = Array.isArray(value) ? "array" : value === null ? "null" : value === undefined ? "missing" : typeof value;
  const bound = typeof expected === "number" || (typeof expected === "string" && /^[a-z]+$/.test(expected)) ? " " + expected : "";
  return (fields.join(".") || "arguments") + ": " + rule + bound + ", received " + actual;
}

export async function schemaDetail(schema: unknown, args: Record<string, unknown>): Promise<string | undefined> {
  if (!schema) return;
  if (isInteropZodSchema(schema)) {
    const result = await interopSafeParseAsync(schema, args);
    if (result.success) return;
    const issue = result.error.issues[0];
    if (!issue) return "invalid arguments";
    return fieldDetail(args, issue.path, typeof issue.code === "string" ? issue.code : "invalid", "expected" in issue ? issue.expected
      : "minimum" in issue ? issue.minimum : "maximum" in issue ? issue.maximum : undefined);
  }
  const result = new Validator(schema as ConstructorParameters<typeof Validator>[0]).validate(args);
  if (result.valid) return;
  const issue = result.errors.at(-1);
  if (!issue) return "invalid arguments";
  const path = issue.instanceLocation.split("/").slice(1);
  let expected: unknown = schema;
  for (const key of issue.keywordLocation.split("/").slice(1)) {
    expected = expected && typeof expected === "object" && Object.hasOwn(expected, key)
      ? (expected as Record<string, unknown>)[key] : undefined;
  }
  return fieldDetail(args, path, issue.keyword, expected);
}

export type RejectedCall = { id: string; detail: string };

// Keep a provider-compatible call/result pair, without storing invalid arguments
// in either SDK copy. Persist the rejection with the graph for checkpoint replay.
export function withRejections(message: AIMessage, rejected: RejectedCall[]) {
  const ids = new Set(rejected.map(item => item.id));
  const { tool_calls: _raw, ...kwargs } = message.additional_kwargs;
  const content = typeof message.content === "string" ? message.content :
    message.content.filter(block => block.type !== "input_json_delta" && block.type !== "tool_use" && block.type !== "function_call");
  // Responses replays response_metadata.output in preference to tool_calls.
  const metadata = { ...message.response_metadata };
  omitCoreArguments(metadata, ids);
  if (Array.isArray(metadata.output)) {
    metadata.output = metadata.output.map(item => item?.type === "function_call" && ids.has(item.call_id)
      ? { ...item, arguments: "{}" } : item);
  }
  return new AIMessage({
    id: message.id, content, additional_kwargs: kwargs, usage_metadata: message.usage_metadata,
    response_metadata: { ...metadata, desktopRejectedTools: rejected },
    tool_calls: message.tool_calls?.map(call => call.id && ids.has(call.id) ? { ...call, args: {} } : call),
  });
}

export function rejectedCall(message: AIMessage, id: string | undefined): string | undefined {
  const rejected = message.response_metadata.desktopRejectedTools;
  if (!Array.isArray(rejected)) return;
  const entry = rejected.find(item => item?.id === id);
  return typeof entry?.detail === "string" ? entry.detail : undefined;
}
