import { commands, type AiChatMessage, type PredictionSource } from "../../lib/ipc/bindings";
import { commandData } from "../local-terminal/ipc";

export type Turn = Pick<AiChatMessage, "id" | "role" | "content" | "status"> &
  Partial<Pick<AiChatMessage, "conversationId" | "generationKind" | "contextCompression" | "updatedAt">>;

export function predictionSource(messages: readonly Turn[], conversationId: string | null): PredictionSource | null {
  const reply = messages.at(-1);
  if (!reply || reply.role !== "assistant" || reply.status !== "completed" || !reply.content.trim()
    || reply.contextCompression || (reply.generationKind && reply.generationKind !== "chat")) return null;
  if (conversationId !== null) {
    if (reply.conversationId !== conversationId) return null;
    // Only the host reads the stored thread and resolves its memory scope.
    return { kind: "conversation", conversationId, replyId: reply.id };
  }
  if (messages.some(message => message.conversationId)) return null;
  const history = messages.slice(-12).filter(message => message.status === "completed")
    .map(({ role, content }) => ({ role, content }));
  return history.some(turn => turn.role === "user" && turn.content.trim())
    ? { kind: "transient", messages: history } : null;
}

export function requestPrediction(source: PredictionSource, modelConfigId: string, receive: (value: string | null) => void) {
  const requestId = crypto.randomUUID();
  let active = true;
  let started = false;
  // StrictMode may clean up a just-mounted effect before its first microtask.
  queueMicrotask(async () => {
    if (!active) return;
    started = true;
    let value: string | null;
    try {
      value = await commandData(commands.predictAiMessage({ requestId, modelConfigId, source }));
    } catch {
      // Optional suggestions must not turn a successful chat into a failed turn.
      value = null;
    }
    if (active) {
      active = false;
      receive(value);
    }
  });
  return () => {
    if (started && active) void commandData(commands.cancelAiPrediction(requestId)).catch(() => undefined);
    active = false;
  };
}
