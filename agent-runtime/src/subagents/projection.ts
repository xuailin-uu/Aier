import { AIMessage, ToolMessage, type BaseMessage } from "@langchain/core/messages";

type Fields = Record<string, unknown>;

function fields(value: unknown): value is Fields {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function receipt(content: string): Fields | undefined {
  try {
    const data: unknown = JSON.parse(content);
    if (fields(data) && !("error" in data)) return data;
  } catch {
    // Archived previews and tool errors are not control envelopes.
  }
}

// Only the visible request can prove that a description is redundant. After
// compaction or recovery the originating tool call may no longer be present.
export function projectBranchReceipts(messages: BaseMessage[], canFollowUp = false): BaseMessage[] {
  const assignments = new Map<string, { id: string; args: Fields }>();
  const calls = new Map<string, Fields>();
  return messages.map(message => {
    if (AIMessage.isInstance(message)) {
      calls.clear();
      for (const call of message.tool_calls ?? []) {
        if (call.id && call.name === "spawn_agent") calls.set(call.id, call.args);
      }
    }
    if (!ToolMessage.isInstance(message) || message.status === "error" || typeof message.content !== "string") return message;
    if (message.name === "spawn_agent") {
      const args = calls.get(message.tool_call_id);
      const created = args && receipt(message.content);
      if (args && typeof created?.runId === "string" && typeof created.id === "string") {
        assignments.set(created.runId, { id: created.id, args });
      }
      return message;
    }
    if (message.name !== "wait_agent" && message.name !== "list_agents") return message;
    const envelope = receipt(message.content);
    const rows = envelope?.[message.name === "wait_agent" ? "events" : "items"];
    if (!Array.isArray(rows)) return message;
    let changed = false;
    for (const row of rows) {
      if (!fields(row) || typeof row.runId !== "string" || typeof row.id !== "string" || "error" in row) continue;
      if (row.state === "failed" || row.state === "interrupted") {
        if (canFollowUp && message.name === "wait_agent" && row.state === "failed" && row.complete === false) {
          row.continuation = { tool: "followup_task", id: row.id,
            guidance: "If recovery was requested and is safe, continue on this branch with its history before reporting. Do not repeat side effects." };
          changed = true;
        }
        continue;
      }
      // The host's call hash joins UI records. All model operations use id and runId.
      if (typeof row.parentCallId === "string" && row.parentCallId.startsWith("subagent:")) {
        delete row.parentCallId;
        changed = true;
      }
      const origin = assignments.get(row.runId);
      if (!origin || origin.id !== row.id) continue;
      for (const key of ["description", "role", "context"]) {
        if (key in row && JSON.stringify(row[key]) === JSON.stringify(origin.args[key])) {
          delete row[key];
          changed = true;
        }
      }
    }
    return changed ? new ToolMessage({ ...message, content: JSON.stringify(envelope) }) : message;
  });
}
