import { deflateRaw, inflateRaw } from "node:zlib";
import { isDeepStrictEqual, promisify } from "node:util";
import type { RunnableConfig } from "@langchain/core/runnables";
import {
  BaseCheckpointSaver, WRITES_IDX_MAP,
  type Checkpoint, type CheckpointListOptions, type CheckpointMetadata, type CheckpointTuple, type PendingWrite,
} from "@langchain/langgraph-checkpoint";
import { z } from "zod";
import { AgentFailure, type RunControl } from "./protocol.js";

const compress = promisify(deflateRaw);
const decompress = promisify(inflateRaw);
const packed = z.tuple([z.string(), z.string()]);
const stored = z.object({
  id: z.string(), parent: z.string().nullable(), data: packed,
  writes: z.array(z.tuple([z.string(), z.string(), packed])),
});

// The private pipe is already bound to one host-owned task. No request can select another thread.
export class DesktopCheckpointer extends BaseCheckpointSaver {
  constructor(private readonly thread: string, private readonly control: RunControl) { super(); }

  private config(id: string): RunnableConfig {
    return { configurable: { thread_id: this.thread, checkpoint_ns: "", checkpoint_id: id } };
  }
  private id(config: RunnableConfig) {
    if (config.configurable?.thread_id !== this.thread || config.configurable?.checkpoint_ns) {
      throw new AgentFailure("ai.agent_checkpoint_invalid");
    }
    return config.configurable?.checkpoint_id as string | undefined;
  }
  private async pack(value: unknown): Promise<[string, string]> {
    const [type, bytes] = await this.serde.dumpsTyped(value);
    if (bytes.length > 64 * 1024 * 1024) throw new AgentFailure("ai.agent_checkpoint_invalid");
    if (bytes.length > 4096) {
      const compressed = await compress(bytes, { level: 1 });
      if (compressed.length < bytes.length) return ["deflate:" + type, compressed.toString("base64")];
    }
    return [type, Buffer.from(bytes).toString("base64")];
  }
  private async unpack([type, data]: [string, string]) {
    const bytes = Buffer.from(data, "base64");
    if (type.startsWith("deflate:")) return this.serde.loadsTyped(type.slice(8), await decompress(bytes, { maxOutputLength: 64 * 1024 * 1024 }));
    return this.serde.loadsTyped(type, bytes);
  }

  async getTuple(config: RunnableConfig): Promise<CheckpointTuple | undefined> {
    const value = await this.control.storage({ op: "get", id: this.id(config) });
    if (value === null) return undefined;
    try {
      const row = stored.parse(value);
      const [checkpoint, metadata] = await this.unpack(row.data) as [Checkpoint, CheckpointMetadata];
      if (checkpoint.v !== 4 || checkpoint.id !== row.id) throw new AgentFailure("ai.agent_checkpoint_invalid");
      return { config: this.config(row.id), checkpoint, metadata,
        ...(row.parent ? { parentConfig: this.config(row.parent) } : {}),
        pendingWrites: await Promise.all(row.writes.map(async ([task, channel, data]) =>
          [task, channel, await this.unpack(data)] as [string, string, unknown])) };
    } catch {
      throw new AgentFailure("ai.agent_checkpoint_invalid");
    }
  }

  async *list(config: RunnableConfig, options?: CheckpointListOptions) {
    let tuple = await this.getTuple(config);
    let remaining = options?.limit ?? Infinity;
    const before = options?.before && this.id(options.before);
    while (tuple && remaining > 0) {
      if ((!before || tuple.checkpoint.id < before) && Object.entries(options?.filter ?? {})
        .every(([key, value]) => Object.entries(tuple?.metadata ?? {}).some(([k, v]) => k === key && isDeepStrictEqual(v, value)))) {
        yield tuple;
        remaining--;
      }
      tuple = tuple.parentConfig && await this.getTuple(tuple.parentConfig);
    }
  }

  async put(config: RunnableConfig, checkpoint: Checkpoint, metadata: CheckpointMetadata) {
    if (metadata.step > 64) throw new AgentFailure("ai.agent_step_limit");
    const data = await this.pack([checkpoint, metadata]);
    await this.control.storage({ op: "put", id: checkpoint.id, parent: this.id(config), data,
      todos: checkpoint.channel_values.todos });
    return this.config(checkpoint.id);
  }

  async putWrites(config: RunnableConfig, writes: PendingWrite[], task: string, path = "") {
    const rows = await Promise.all(writes.map(async ([channel, value], index) =>
      [WRITES_IDX_MAP[channel] ?? index, channel, await this.pack(value)]));
    await this.control.storage({ op: "writes", id: this.id(config), task, path, rows });
  }

  async deleteThread(): Promise<void> {
    throw new AgentFailure("ai.agent_checkpoint_invalid"); // Conversation deletion belongs to the host.
  }
}
