import { randomUUID } from "node:crypto";
import { AgentFailure, type RunControl } from "./protocol.js";

// Only typed user blocks can resolve a host reference. Keep file bytes out of the
// graph and stream with backpressure so even a large request fits the worker job.
export function attachRequestData(body: string, control: RunControl) {
  if (!body.includes("desktop-attachment-")) return;
  const payload = JSON.parse(body);
  const separator = randomUUID();
  const parts: { key: string; size: number }[] = [];
  for (const message of payload.input ?? payload.messages ?? []) {
    if (message.role !== "user" || !Array.isArray(message.content)) continue;
    for (const block of message.content) {
      if (!["file", "input_file", "image_url", "input_image"].includes(block.type)) continue;
      const target = block.type === "file" ? block.file : block.type === "image_url" ? block.image_url : block;
      const key = block.type === "image_url" ? "url" : block.type === "input_image" ? "image_url" : "file_data";
      const raw = target?.[key];
      if (typeof raw !== "string") continue;
      const match = /^data:[a-z0-9.+/-]+;base64,desktop-attachment-([a-f0-9]{64})-(\d+)$/u.exec(raw);
      if (!match) continue;
      target[key] = raw.slice(0, raw.indexOf(",") + 1) + separator;
      parts.push({ key: match[1]!, size: Number(match[2]) });
    }
  }
  if (!parts.length) return;
  const strings = JSON.stringify(payload).split(separator);
  const length = strings.reduce((n, text) => n + Buffer.byteLength(text), 0) + parts.reduce((n, part) => n + part.size, 0);
  if (length > 512 * 1024 * 1024) throw new AgentFailure("ai.attachment_total_limit");
  let index = 0, offset = 0;
  const encoder = new TextEncoder();
  const stream = new ReadableStream<Uint8Array>({
    async pull(controller) {
      const part = parts[index];
      if (!offset) controller.enqueue(encoder.encode(strings[index]));
      if (!part) return controller.close();
      const chunk = await control.inputChunk(part.key, offset);
      offset += chunk.length;
      if (offset > part.size) throw new AgentFailure("ai.agent_protocol_error");
      controller.enqueue(encoder.encode(chunk));
      if (offset === part.size) {
        index++;
        offset = 0;
      }
    },
  });
  return { stream, length };
}
