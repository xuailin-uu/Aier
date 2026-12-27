import { createHash } from "node:crypto";
import { deflateRaw, inflateRaw } from "node:zlib";
import { isDeepStrictEqual, promisify } from "node:util";
import type { RunnableConfig } from "@langchain/core/runnables";
import {
  BaseCheckpointSaver, WRITES_IDX_MAP,
  type Checkpoint, type CheckpointListOptions, type CheckpointMetadata, type CheckpointTuple, type PendingWrite,
} from "@langchain/langgraph-checkpoint";
import { z } from "zod";
import { AgentFailure, isControlFailure, type RunControl } from "./protocol.js";

const compress = promisify(deflateRaw);
const decompress = promisify(inflateRaw);
const packed = z.tuple([z.string(), z.string()]);
const stored = z.object({
  id: z.string(), parent: z.string().nullable(), data: packed,
  writes: z.array(z.tuple([z.string(), z.string(), packed])),
});

// Keep only a fingerprint in memory. Deltas reference one immutable full checkpoint
// in the same task, never another delta, so restore requires at most one extra read.
const reference = z.object({
  id: z.string(), offset: z.int().nonnegative(), length: z.int().positive(),
  hash: z.string(), head: z.string(), tail: z.string(),
});
type Anchor = Pick<z.infer<typeof reference>, "id" | "offset" | "length" | "hash">;
const digest = (data: Uint8Array) => createHash("sha256").update(data).digest("hex");

// The private pipe is already bound to one host-owned task. No request can select another thread.
export class DesktopCheckpointer extends BaseCheckpointSaver {
  constructor(private readonly thread: string, private readonly control: RunControl) { super(); }

  subagentProtocol?: 1;
  pendingFork?: string;
  toolProtocol?: "concise" | "concise-v2";
  loadedMcp?: string[];

  private config(id: string): RunnableConfig {
    return { configurable: { thread_id: this.thread, checkpoint_ns: "", checkpoint_id: id } };
  }
  private id(config: RunnableConfig) {
    if (config.configurable?.thread_id !== this.thread || config.configurable?.checkpoint_ns) {
      throw new AgentFailure("ai.agent_checkpoint_invalid");
    }
    return config.configurable?.checkpoint_id as string | undefined;
  }
  private anchor?: Anchor;
  private async encode(type: string, bytes: Uint8Array): Promise<[string, string]> {
    if (bytes.length > 4096) {
      const compressed = await compress(bytes, { level: 6 });
      if (compressed.length < bytes.length) return ["deflate:" + type, compressed.toString("base64")];
    }
    return [type, Buffer.from(bytes).toString("base64")];
  }
  private async pack(value: unknown) {
    const [type, bytes] = await this.serde.dumpsTyped(value);
    return this.encode(type, bytes);
  }
  private async snapshot(value: unknown, id: string) {
    const [type, raw] = await this.serde.dumpsTyped(value);
    const bytes = Buffer.from(raw.buffer, raw.byteOffset, raw.byteLength);
    const offset = type === "json" ? bytes.indexOf('"messages":') : -1;
    if (offset >= 0 && bytes.length - offset >= 64 * 1024) {
      const base = this.anchor;
      if (base && base.id !== id && offset + base.length <= bytes.length &&
          digest(bytes.subarray(offset, offset + base.length)) === base.hash) {
        const delta = { ...base, head: bytes.subarray(0, offset).toString("base64"),
          tail: bytes.subarray(offset + base.length).toString("base64") };
        return { data: await this.encode("desktop-delta-v1", Buffer.from(JSON.stringify(delta))) };
      }
      // Leave the mutable end of the message history and graph metadata in the suffix.
      const length = Math.floor((bytes.length - offset) * 0.9);
      const anchor = { id, offset, length, hash: digest(bytes.subarray(offset, offset + length)) };
      return { data: await this.encode(type, bytes), anchor };
    }
    return { data: await this.encode(type, bytes) };
  }
  private async decode([type, data]: [string, string]): Promise<[string, Buffer]> {
    const bytes = Buffer.from(data, "base64");
    return type.startsWith("deflate:") ? [type.slice(8), await decompress(bytes)] : [type, bytes];
  }
  private async unpack(data: [string, string]) {
    const [type, bytes] = await this.decode(data);
    if (type !== "desktop-delta-v1") return this.serde.loadsTyped(type, bytes);
    const ref = reference.parse(JSON.parse(bytes.toString()));
    const row = stored.parse(await this.control.storage({ op: "get", id: ref.id }));
    const [baseType, base] = await this.decode(row.data);
    const prefix = base.subarray(ref.offset, ref.offset + ref.length);
    if (row.id !== ref.id || baseType !== "json" || prefix.length !== ref.length || digest(prefix) !== ref.hash) {
      throw new AgentFailure("ai.agent_checkpoint_invalid");
    }
    return this.serde.loadsTyped("json", Buffer.concat([
      Buffer.from(ref.head, "base64"), prefix, Buffer.from(ref.tail, "base64"),
    ]));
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
    } catch (error) {
      if (isControlFailure(error)) throw error;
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
    const tagged = {
      ...metadata,
      ...(this.pendingFork && {desktopPendingFork: this.pendingFork}),
      ...(this.subagentProtocol && { desktopSubagentProtocol: this.subagentProtocol }),
      ...(this.toolProtocol ? { desktopToolProtocol: this.toolProtocol } : {}),
      ...(this.loadedMcp?.length ? { desktopLoadedMcp: [...this.loadedMcp] } : {}),
    };
    const { data, anchor } = await this.snapshot([checkpoint, tagged], checkpoint.id);
    await this.control.storage({ op: "put", id: checkpoint.id, parent: this.id(config), data,
      todos: checkpoint.channel_values.todos });
    if (anchor) this.anchor = anchor;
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
