import { randomUUID } from "node:crypto";
import { AIMessage, ToolMessage, type BaseMessage } from "@langchain/core/messages";
import { z } from "zod";
import { AgentFailure, branchDiagnostics, errorCode, type RunControl } from "../protocol.js";
import { fingerprint, seedSchema, type Seed } from "./context.js";
import { Turn, handle, lease, type Host } from "./turn.js";
import { assignment, type Operation } from "./tools.js";

const listing = z.object({
  items: z.array(handle.extend({
    parentCallId: z.string().nullish(), name: z.string(), description: z.string(), ordinal: z.number(), pendingMessages: z.number().optional(),
    role: z.string(), context: z.object({ mode: z.string() }), delivered: z.boolean(), result: z.string().nullish(),
  })),
  seq: z.number(), timedOut: z.boolean().optional(),
});
type Item = z.infer<typeof listing>["items"][number];
const terminal = (state: string) => ["succeeded", "failed", "interrupted"].includes(state);
const agentPage = z.object({ items: z.array(handle) });
const agentEvents = z.object({ events: z.array(handle.extend({ complete: z.boolean().optional() })) });

// Call IDs, page cursors and unrelated branches' clock ticks are not new evidence.
export function branchQueryEvidence(name: string, content: string): string | undefined {
  if (name !== "list_agents" && name !== "wait_agent") return;
  try {
    const value: unknown = JSON.parse(content);
    const rows = name === "list_agents" ? agentPage.parse(value).items : agentEvents.parse(value).events;
    return fingerprint([name, rows]);
  } catch {
    // A rejected query can contain a plain tool error. Use the normal failed-read path.
  }
}

const report = z.object({
  summary: z.string().trim().min(1),
  evidenceRefs: z.array(z.string()).default([]),
  artifactRefs: z.array(z.string()).default([]),
  gaps: z.array(z.string()).default([]),
  complete: z.boolean(),
});

// Only the host can attest the state and identity. Model-provided references
// remain untrusted data and must go through the usual evidence authorization.
function resultFields(state: string, text: string | null | undefined) {
  if (text && state === "succeeded") {
    try {
      const parsed = report.safeParse(JSON.parse(text));
      if (parsed.success) return {status: state, ...parsed.data};
    } catch {
      // Plain text reports remain readable across protocol versions.
    }
  }
  return { status: state, summary: text ?? "", evidenceRefs: [], artifactRefs: [],
    gaps: state === "succeeded" ? [] : [text || state], complete: state === "succeeded" && !!text };
}

const failure = z.object({error: z.string()});
type Execute = (turn: Turn, seed: Seed) => Promise<void>;
type Delegate = <T>(work: () => Promise<T>) => Promise<T>;

export class BranchCoordinator {
  private readonly active = new Map<string, { runId: string; abort: AbortController; done: Promise<void> }>();
  private readonly delivered = new Map<string, string>();
  private readonly host: Host;
  private closing = false;
  private page?: { token: string; items: Item[]; seq: number; offset: number };
  private readonly capacity: number;
  private readonly pageBytes: number;
  private unreadIds: string[] = [];
  private waiting?: {ids:string[];afterSeq:number};
  private readonly signal: AbortSignal;

  constructor(control: RunControl, private delegate: Delegate, private execute: Execute, capacity: number, pageBytes: number) {
    this.capacity = capacity;
    this.pageBytes = pageBytes;
    this.signal = control.abort.signal;
    this.host = async (action, data, timeout) => {
      const value = await control.storage({op: "subagent", action, data}, timeout);
      const problem = failure.safeParse(value);
      if (problem.success) throw new AgentFailure(problem.data.error);
      return value;
    };
  }

  private async list(pendingOnly: boolean) {
    return listing.parse(await this.host("list", pendingOnly ? {pendingOnly} : {}));
  }

  private async restore() {
    const list = await this.list(true);
    this.schedule(list.items);
    return list;
  }

  // One immutable listing per parent. Cursors never expose storage keys or let
  // a client read another session. Restarting the graph invalidates the snapshot.
  private async listPage(parentId?: string, cursor?: string) {
    if (!cursor) {
      const {items,seq} = await this.list(false);
      if (parentId && items.some(item => item.parentId !== parentId)) throw new AgentFailure("not_found");
      this.page = {items: items.map(({result, ...item}) => item), seq, token: randomUUID(), offset: 0};
    }
    const page = this.page;
    if (!page || (cursor && page.token !== cursor)) throw new AgentFailure("invalid_cursor");
    const rows: Item[] = [];
    let bytes = 0;
    while (page.offset < page.items.length) {
      const item = page.items[page.offset];
      bytes += Buffer.byteLength(JSON.stringify(item));
      if (rows.length && bytes > this.pageBytes) break;
      rows.push(item);
      page.offset++;
    }
    const more = page.offset < page.items.length;
    if (!more) this.page = undefined;
    else page.token = randomUUID();
    return {items: this.project(rows, false), seq: page.seq, ...(more && {nextCursor:page.token})};
  }

  private schedule(items: Item[]) {
    if (this.closing || !this.capacity || this.signal.aborted) return;
    const runs = items.filter(item => !terminal(item.state)).sort((a,b) => a.ordinal - b.ordinal);
    for (const item of runs) {
      const current = this.active.get(item.id);
      if (current) {
        if (current.runId === item.runId && item.state === "cancelling") current.abort.abort();
        continue;
      }
      if (item.state === "paused" || this.active.size >= this.capacity) continue;
      const abort = new AbortController();
      const signal = AbortSignal.any([this.signal, abort.signal]);
      const done = this.delegate(() => this.run(item, signal, abort)).then(async claimed => {
        if (!claimed || this.closing) return;
        this.active.delete(item.id);
        await this.restore();
      }).finally(() => {
        if (this.active.get(item.id)?.abort === abort) this.active.delete(item.id);
      });
      // Surface infrastructure errors at the next boundary, without poisoning siblings.
      done.catch(error => { if (!this.closing) this.failure = error; });
      this.active.set(item.id, {runId: item.runId, abort, done});
    }
  }

  private failure?: unknown;
  check() {
    if (this.failure) throw this.failure;
  }

  private async observe(item: Item, seq: number, abort: AbortController) {
    while (!abort.signal.aborted && !this.signal.aborted && !this.closing) {
      const changes = await this.wait([item.id], seq);
      seq = changes.seq;
      const row = changes.items.find(r => r.runId === item.runId);
      if (row && terminal(row.state)) return;
      if (row?.state === "cancelling") abort.abort();
    }
  }

  private async run(item: Item, signal: AbortSignal, abort: AbortController) {
    const parentCallId = item.parentCallId ?? "subagent:" + fingerprint([item.id, item.runId, randomUUID()]);
    const claim = await this.host("claim", {id: item.id, runId: item.runId, parentCallId}).catch(error => {
      if (error instanceof AgentFailure && ["busy", "run_closed"].includes(error.code)) return null;
      throw error;
    });
    if (!claim) return false;
    const run = lease.parse(claim);
    const turn = new Turn(run, parentCallId, signal, this.host);
    if (run.state === "cancelling") abort.abort();
    const watch = this.observe(item, run.seq, abort).catch(error => {
      if (!signal.aborted && !this.closing) abort.abort(error);
    });
    try {
      signal.throwIfAborted();
      await branchDiagnostics.run(parentCallId, () => this.execute(turn, seedSchema.parse(JSON.parse(run.seed))));
    } catch (e) {
      if (this.signal.aborted || this.closing) return false;
      const cancelled = signal.aborted || ["cancelling","ai.agent_cancelled"].includes(errorCode(e));
      await turn.settle(cancelled ? "interrupted" : "failed", cancelled ? "interrupted" : errorCode(e));
    } finally {
      abort.abort();
      if (!this.closing && !this.signal.aborted) await watch;
    }
    return true;
  }

  private async wait(ids: string[], afterSeq: number, timeoutMs?: number, requestedByModel = false) {
    // Storage RPCs have a transport deadline. Renew an unbounded wait on that boundary.
    const deadline = timeoutMs === undefined ? Infinity : performance.now() + timeoutMs;
    for (;;) {
      if (requestedByModel && timeoutMs === undefined && afterSeq > 0) {
        // A model waiting for the current work cannot advance a closed or paused branch.
        // Read only its authorized targets. A newer round on the same ID can still be active.
        const snapshot = listing.parse(await this.host("wait", { ids, afterSeq: 0, timeoutMs: 0 }));
        if (afterSeq > snapshot.seq) throw new AgentFailure("invalid_cursor");
        if (snapshot.items.length && snapshot.items.every(item =>
          item.seq <= afterSeq && (terminal(item.state) || item.state === "paused"))) {
          const unread = snapshot.items.some(item =>
            terminal(item.state) && !item.delivered && !this.delivered.has(item.runId));
          return { seq: snapshot.seq, items: [], timedOut: false, quiescent: true, unread };
        }
      }
      const interval = Math.max(0, Math.min(240_000, Math.ceil(deadline - performance.now())));
      const result = listing.parse(await this.host("wait", {ids, afterSeq, timeoutMs: interval}));
      if (!result.timedOut || performance.now() >= deadline || this.closing) return result;
      afterSeq = result.seq;
    }
  }

  // Only acknowledge results once the parent has crossed a durable graph boundary.
  async acknowledge(recovered?: BaseMessage[]) {
    // The previous worker may have persisted the wait result but missed its ACK.
    if (recovered) for (const message of recovered) {
      if (!ToolMessage.isInstance(message) || message.name !== "wait_agent" || typeof message.content !== "string") continue;
      try {
        const parsed = agentEvents.safeParse(JSON.parse(message.content));
        if (parsed.success) for (const event of parsed.data.events) {
          if (event.complete !== undefined && terminal(event.state)) this.delivered.set(event.runId, event.id);
        }
      } catch {
        // Archived previews are not complete delivery receipts.
      }
    }
    for (const [runId, id] of this.delivered) {
      await this.host("ack", {id, runId});
      this.delivered.delete(runId);
    }
  }

  private project(items: Item[], includeResults: boolean) {
    return items.map(({result, delivered, ...item}) => {
      if (includeResults && terminal(item.state) && !delivered && !this.delivered.has(item.runId)) {
        this.delivered.set(item.runId, item.id);
        return {...item, ...resultFields(item.state, result)};
      }
      return {...item, hasResult: terminal(item.state)};
    });
  }

  async invoke(op: Operation, args: Record<string, unknown>, operationId: string, seed?: string) {
    switch (op) {
      case "spawn_agent":
      case "followup_task": {
        const { join: _join, ...input } = args;
        const data = op === "spawn_agent" ? {role: "general-purpose", ...assignment.parse(input), seed} : args;
        const receipt = handle.parse(await this.host(op === "spawn_agent" ? "spawn" : "followup",
          {...data, operationId, parentCallId: operationId}));
        await this.restore();
        return receipt;
      }
      case "send_message":
      case "interrupt_agent": {
        const receipt = await this.host(op === "send_message" ? "send" : "interrupt", {...args, operationId});
        if (op === "interrupt_agent") await this.restore();
        return receipt;
      }
      case "list_agents": return this.listPage(args.parentId as string | undefined, args.cursor as string | undefined);
      case "wait_agent": {
        const ids = args.ids as string[];
        const result = await this.wait(ids, Number(args.afterSeq), args.timeoutMs as number | undefined, true);
        return { events: this.project(result.items, true), seq: result.seq, more: false, timedOut: result.timedOut,
          ...("quiescent" in result && { quiescent: true, unread: result.unread }) };
      }
    }
  }

  async joinBatch(messages: readonly BaseMessage[]) {
    if (!this.pending || !this.capacity) return;
    let start = messages.length;
    while (start && ToolMessage.isInstance(messages[start - 1])) start--;
    const proposal = messages[start - 1];
    if (!proposal || !AIMessage.isInstance(proposal)) return;
    const calls = proposal.tool_calls;
    if (!calls?.length || calls.length !== messages.length - start ||
        !calls.every(c => c.name === "spawn_agent" && c.args.join === true)) return;

    const runs = new Map<string, string>();
    for (const message of messages.slice(start)) {
      if (!ToolMessage.isInstance(message) || message.name !== "spawn_agent" ||
          message.status === "error" || typeof message.content !== "string") return;
      try {
        const { id, runId } = handle.parse(JSON.parse(message.content));
        runs.set(id, runId);
      } catch {
        return;
      }
    }

    for (;;) {
      this.check();
      const active = [...runs].flatMap(([id, runId]) => {
        const task = this.active.get(id);
        return task?.runId === runId ? task.done : [];
      });
      if (!active.length) break;
      await Promise.all(active);
    }
    return { ids: [...runs.keys()], afterSeq: 0 };
  }

  get hasNextPage() { return !!this.page; }
  collectUnread() {
    if (this.unreadIds.length) return { ids: this.unreadIds, afterSeq: 0, timeoutMs: 0 };
  }

  get pending() { return !!this.waiting; }
  waitForPending() {
    if (!this.waiting) throw new AgentFailure("ai.agent_protocol_error");
    return this.waiting;
  }
  async refresh() {
    this.check();
    const {items,seq} = await this.restore();
    const unread = items.filter(r => terminal(r.state) && !r.delivered && !this.delivered.has(r.runId));
    this.unreadIds = [...new Set(unread.map(item => item.id))];
    const ids = [...new Set([...unread, ...items.filter(item => this.capacity && !terminal(item.state) && item.state !== "paused")].map(item => item.id))];
    this.waiting = ids.length ? { ids, afterSeq: unread.length ? Math.min(...unread.map(item => item.seq)) - 1 : seq } : undefined;
  }

  async close() {
    this.closing = true;
    const work = [...this.active.values()];
    for (const w of work) w.abort.abort();
    await Promise.allSettled(work.map(w => w.done));
  }
}
