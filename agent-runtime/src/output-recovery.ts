import { AIMessage } from "@langchain/core/messages";
import { AgentFailure, type Configuration, type OutputPolicy } from "./protocol.js";

export function completionReason(message: AIMessage, format: Configuration["format"]): NonNullable<OutputPolicy["reason"]> {
  const meta = message.response_metadata;
  const stop = meta.stop_reason ?? message.additional_kwargs.stop_reason;
  const details = meta.incomplete_details;
  const reason = details && typeof details === "object" && "reason" in details ? details.reason : undefined;
  if (meta.finish_reason === "content_filter" || reason === "content_filter") return "content_filter";
  // Some adapters map all response.incomplete events to "length". Only trust
  // the actual Responses reason when deciding whether text can be continued.
  if (format === "responses") {
    if (meta.status === "completed") return "completed";
    if (meta.status !== "incomplete") return "missing_end";
    return reason === "max_output_tokens" ? "length" : "incomplete";
  }
  const end = format === "anthropicMessages" ? stop : meta.finish_reason;
  if (!end) return "missing_end";
  return end === "length" || end === "max_tokens" || end === "max_output_tokens" ? "length" : "completed";
}

export function verifyCompletion(reason: OutputPolicy["reason"]) {
  if (reason === "completed") return;
  if (reason === "content_filter") throw new AgentFailure("ai.content_filtered");
  if (reason === "length") throw new AgentFailure("ai.agent_output_limit");
  if (reason === "missing_end") throw new AgentFailure("ai.agent_missing_end");
  throw new AgentFailure("ai.agent_incomplete_response");
}

export function isPlainTextRequest(parameters: Configuration["parameters"]) {
  const text = parameters.text;
  const format = parameters.response_format ?? (text && typeof text === "object" && "format" in text ? text.format : undefined);
  return format === undefined || (format !== null && typeof format === "object" && "type" in format && format.type === "text");
}

export function hasToolFragment(message: AIMessage) {
  return Boolean(message.tool_calls?.length || message.invalid_tool_calls?.length ||
    (Array.isArray(message.additional_kwargs.tool_calls) && message.additional_kwargs.tool_calls.length) ||
    (Array.isArray(message.content) && message.content.some(block =>
      ["tool_use", "tool_call", "function_call", "input_json_delta", "server_tool_use"].includes(block.type))));
}

// Use a short exact overlap to verify the join, including indentation in code.
// The whole draft remains in history. Never guess at a missing join.
function anchor(text: string) {
  const end = text.trimEnd();
  const line = end.slice(end.lastIndexOf("\n") + 1);
  return Array.from(line.slice(-64)).slice(-32).join("").trimStart();
}

const completeMarker = "[[DESKTOP_ANSWER_COMPLETE]]";

export function continuationPrompt(text: string, verifyDraft = false) {
  return "Continue the unfinished assistant answer as plain text, without tools or a preamble. " +
    "Start by copying this exact suffix once (JSON string, omit outer quotes): " + JSON.stringify(anchor(text)) +
    ". Then finish from that point, preserving code indentation and line breaks. Do not repeat earlier sections." +
    (verifyDraft ? " Check the draft against the user request and confirmed results. Only if it already answers the entire request, " +
      "return the exact suffix followed immediately by " + completeMarker + " and nothing else." : "");
}

export function joinContinuation(draft: string, message: AIMessage, mode: "length" | "partial" | "verify" | "resume" = "length") {
  const next = message.text;
  const suffix = anchor(draft);
  const prefix = next.startsWith(draft) ? draft : suffix;
  const matches = prefix && next.startsWith(prefix);
  const rest = next.slice(prefix.length);
  const confirmed = mode === "verify" && matches && rest.trim() === completeMarker;
  if (!confirmed && (!matches || !rest.trim() || rest.includes(completeMarker))) {
    if (mode === "partial") throw new AgentFailure("ai.agent_incomplete_response");
    if (mode === "length" && matches && !rest.trim()) throw new AgentFailure("ai.agent_output_limit");
    throw new AgentFailure("ai.agent_continuation_mismatch");
  }
  const whitespace = draft.slice(draft.trimEnd().length);
  const content = confirmed ? draft : prefix === draft || !whitespace || !rest.startsWith(whitespace)
    ? draft + rest : draft.trimEnd() + rest;
  // Provider item IDs and partial reasoning belong to the separate requests.
  // Persist only a single verified assistant message in the graph.
  return new AIMessage({ content, usage_metadata: message.usage_metadata, response_metadata: message.response_metadata });
}
