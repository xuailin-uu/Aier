import { ToolMessage } from "@langchain/core/messages";
import { tool } from "langchain";
import { z } from "zod";
import type { RunControl } from "./protocol.js";

const time = z.string().regex(/^([01]\d|2[0-3]):[0-5]\d$/).describe("24-hour local HH:mm");
const day = z.int().min(1).max(31);
const rule = z.discriminatedUnion("kind", [
  z.strictObject({ kind: z.literal("once"), date: z.string().regex(/^\d{4}-\d{2}-\d{2}$/), time }),
  z.strictObject({ kind: z.literal("hourly"), minute: z.int().min(0).max(59) }),
  z.strictObject({ kind: z.literal("daily"), time }),
  z.strictObject({ kind: z.literal("workdays"), time }),
  z.strictObject({ kind: z.literal("weekly"), weekdays: z.array(z.int().min(1).max(7)).min(1).max(7).describe("Monday=1, Sunday=7"), time }),
  z.strictObject({ kind: z.literal("monthly"), day, time }),
  z.strictObject({ kind: z.literal("yearly"), month: z.int().min(1).max(12), day, time }),
]);

export function scheduleTool(control: RunControl) {
  const name = "create_scheduled_task";
  return tool(async (args, runtime) => {
    const tool_call_id = runtime.toolCall?.id ?? "";
    const reply = await control.callSandbox(name, tool_call_id, args);
    return new ToolMessage({ name, tool_call_id, content: reply.output, status: reply.isError ? "error" : "success" });
  }, {
    name,
    description: "Create a persistent scheduled Agent task only on an explicit user request. Use current_datetime for relative dates. Runs in a dedicated conversation without project access. Omit model and selections to inherit the current model and parameters. Workdays are Monday-Friday. Report the returned nextRun and whether background mode is enabled.",
    schema: z.strictObject({
      prompt: z.string().trim().min(1).max(4000).describe("Self-contained instructions for each run, without the scheduling request. Never include credentials."),
      rule,
      webSearch: z.boolean().optional().describe("Use desktop web search for current public information, e.g. daily news."),
      model: z.string().min(1).max(256).optional().describe("Exact configured model name or ID only if specified by user"),
      generation: z.strictObject({
        temperature: z.number().min(0).max(2).optional(), maxTokens: z.int().min(1).max(1000000).optional(),
        topP: z.number().min(0).max(1).optional(),
      }).optional().describe("Per-run overrides only when explicitly requested"),
      selections: z.array(z.strictObject({ controlId: z.string(), selectedItemIds: z.array(z.string()) })).optional(),
    }),
  });
}
