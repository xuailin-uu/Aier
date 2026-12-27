import { createHash } from "node:crypto";
import { AIMessage, HumanMessage, ToolMessage, mapChatMessagesToStoredMessages, mapStoredMessagesToChatMessages, type BaseMessage } from "@langchain/core/messages";
import { z } from "zod";
import { AgentFailure, type Configuration } from "../protocol.js";

export function fingerprint(data: unknown) {
  return createHash("sha256").update(JSON.stringify(data)).digest("hex");
}

// Host receipts use UUIDs, while the provider may recycle call IDs across turns.
export function receiptId(runId: string, ordinal: number, providerId: string) {
  const hex = fingerprint([runId, ordinal, providerId]);
  return [hex.slice(0,8),hex.slice(8,12),"5"+hex.slice(13,16),"8"+hex.slice(17,20),hex.slice(20,32)].join("-");
}

// Keep provider credentials out of the snapshot. Rebind only to the same effective connection.
export function connectionKey(config: Configuration) {
  const { model, baseUrl, format, parameters, hostedTools, contextLimit } = config;
  return fingerprint({ model, baseUrl, format, parameters, hostedTools, contextLimit });
}

export function closedHistory(history: BaseMessage[]) {
  const pending = new Set<string>();
  for (const m of history) {
    if (ToolMessage.isInstance(m)) {
      if (!pending.delete(m.tool_call_id)) throw new AgentFailure("ai.agent_checkpoint_invalid");
    } else {
      if (pending.size) throw new AgentFailure("ai.agent_checkpoint_invalid");
      if (AIMessage.isInstance(m)) for (const call of m.tool_calls ?? []) {
        if (!call.id || pending.has(call.id)) throw new AgentFailure("ai.agent_checkpoint_invalid");
        pending.add(call.id);
      }
    }
  }
  if (pending.size) throw new AgentFailure("ai.agent_checkpoint_invalid");
  return mapChatMessagesToStoredMessages(history);
}

const serializedMessages = z.array(z.object({ type: z.string(), data: z.looseObject({content: z.unknown()}) }))
  .transform(rows => mapStoredMessagesToChatMessages(rows as unknown as ReturnType<typeof closedHistory>));

export const seedSchema = z.discriminatedUnion("mode", [
  z.object({ mode: z.literal("isolated"), tier: z.enum(["light","standard","advanced"]), modelKey: z.string() }),
  z.object({
    mode: z.literal("fork"), modelKey: z.string(), system: z.string(), memory: z.string(),
    capabilities: z.string(), history: serializedMessages, loaded: z.array(z.string()),
    schemas: z.array(z.tuple([z.string(), z.record(z.string(), z.unknown())])),
    skills: z.array(z.string()),
  }),
]);
export type Seed = z.infer<typeof seedSchema>;
const snapshot = z.object({
  version: z.literal(1), runId: z.string(), history: serializedMessages,
  uncertain: z.string().optional(), loaded: z.array(z.string()).optional(),
  schemas: z.array(z.tuple([z.string(), z.record(z.string(), z.unknown())])).optional(),
  skills: z.array(z.string()).optional(),
});
export type LocalState = Pick<z.infer<typeof snapshot>, "loaded" | "schemas" | "skills">;

export function startTurn(seed: Seed, checkpoint: string | null, runId: string, prompt: string, refs?: string[]) {
  const prior = checkpoint ? snapshot.parse(JSON.parse(checkpoint)) : undefined;
  if (prior?.uncertain) throw new AgentFailure("ai.agent_operation_uncertain");
  const messages = prior?.history ?? (seed.mode === "fork" ? seed.history : []);
  closedHistory(messages);
  if (prior?.runId !== runId) {
    const text = refs?.length ? prompt + "\nEvidence references (data): " + JSON.stringify(refs) : prompt;
    messages.push(new HumanMessage({ id: "assignment:" + runId, content: text }));
  }
  return { messages, prior };
}
