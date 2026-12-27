import { HumanMessage, type BaseMessage } from "@langchain/core/messages";
import { createMiddleware } from "langchain";
import { z } from "zod";
import { AgentFailure } from "../protocol.js";
import { closedHistory, type LocalState } from "./context.js";
import { assignment } from "./tools.js";

export const handle = z.object({
  id: z.string(), runId: z.string(), parentId: z.string(), seq: z.number(), state: z.string(),
});
export const lease = handle.extend({
  branchActivations: z.unknown().optional(), branchSkillError: z.string().optional(),
  generation: z.number(), seen: z.number(), seed: z.string(), checkpoint: z.string().nullable(),
  name: z.string(), description: z.string(), context: assignment.shape.context,
  role: assignment.shape.role.unwrap(), prompt: z.string(),
});
export type Lease = z.infer<typeof lease>;
export type Host = (action: string, data: Record<string, unknown>, timeout?: number) => Promise<unknown>;
const mailbox = z.object({ state: z.string(), messages: z.array(z.object({
  seq: z.number(), text: z.string(), messageId: z.string(),
})) });

export class Turn {
  readonly key;
  private seen: number;
  private boundary?: string;
  local: () => LocalState = () => ({});
  constructor(readonly claim: Lease, readonly parentCallId: string, readonly signal: AbortSignal, private host: Host) {
    const {id, runId, generation, seen} = claim;
    this.key = {id, runId, generation};
    this.seen = seen;
  }

  private encode(history: BaseMessage[]) {
    return JSON.stringify({version: 1, runId: this.key.runId, history: closedHistory(history), ...this.local()});
  }

  // A restart may replay a read. It must never blindly replay an unconfirmed side effect.
  async beforeEffect(callId: string) {
    if (!this.boundary) throw new AgentFailure("ai.agent_checkpoint_missing");
    await this.host("save", { ...this.key, seen: this.seen,
      checkpoint: JSON.stringify({ ...JSON.parse(this.boundary), uncertain: callId }) });
  }

  async receive(history: BaseMessage[]) {
    this.signal.throwIfAborted();
    const value = mailbox.parse(await this.host("mail", { ...this.key, seen: this.seen }));
    if (["cancelling", "interrupted"].includes(value.state)) throw new AgentFailure("ai.agent_cancelled");
    const messages = value.messages.map(m => new HumanMessage({id: "steer:" + m.messageId, content: m.text}));
    const seen = value.messages.at(-1)?.seq ?? this.seen;
    this.boundary = this.encode([...history, ...messages]);
    await this.host("save", {...this.key, seen, checkpoint: this.boundary});
    this.seen = seen;
    return messages;
  }

  middleware() {
    return createMiddleware({
      name: "BranchMailbox",
      beforeModel: async state => {
        const messages = await this.receive(state.messages);
        if (messages.length) return { messages };
      },
    });
  }

  async settle(state: "succeeded" | "failed" | "interrupted", result: string, history?: BaseMessage[]) {
    const receipt = await this.host("settle", { ...this.key, state, result, seen: this.seen,
      ...(history && {checkpoint: this.encode(history)}) });
    return z.object({state: z.string()}).parse(receipt).state;
  }
}
