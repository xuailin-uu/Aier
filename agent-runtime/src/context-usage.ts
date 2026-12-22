import { AIMessage, SystemMessage, ToolMessage, type BaseMessage } from "@langchain/core/messages";
import { contextParts, type Configuration, type ContextParts } from "./protocol.js";

// Keep in sync with the host estimate for ImageDataUrl. The model tokenizes
// visual input after decoding, so transport size has a separate limit.
const imageTokens = 2048;

function isImageBlock(value: unknown): boolean {
  return !!value && typeof value === "object" && "type" in value
    && (value.type === "image" || value.type === "image_url" || value.type === "input_image" || value.type === "input_file"
      || (value.type === "file" && "file" in value));
}

function imageCount(content: unknown): number {
  return Array.isArray(content) ? content.filter(isImageBlock).length : 0;
}

function wireImageCount(messages: unknown): number {
  if (!Array.isArray(messages)) return 0;
  let count = 0;
  for (const message of messages) {
    if (!message || typeof message !== "object") continue;
    if (isImageBlock(message)) count++;
    const content: unknown = message.content ?? message.output;
    if (!Array.isArray(content)) continue;
    count += imageCount(content);
    for (const block of content) {
      // Anthropic nests the image inside a user tool_result block.
      if (block?.type === "tool_result") count += imageCount(block.content);
    }
  }
  return count;
}

// The compactor keeps its existing text headroom and counts image blocks
// without serializing their pixels into the text estimate.
export function contextMessageTokens(message: BaseMessage, format: Configuration["format"], includeReasoning = false): number {
  const assistant = AIMessage.isInstance(message);
  let textBytes = 12 + (assistant ? Buffer.byteLength(JSON.stringify(message.tool_calls ?? [])) : 0);
  if (assistant && includeReasoning && typeof message.additional_kwargs.reasoning_content === "string") {
    textBytes += Buffer.byteLength(message.additional_kwargs.reasoning_content);
  }
  // The pinned Responses serializer drops image blocks from assistant messages.
  const sendsImages = !assistant || format !== "responses";
  const { content } = message;
  if (typeof content === "string") return (textBytes + Buffer.byteLength(content)) / 2;
  let media = 0;
  textBytes += 2 + Math.max(0, content.length - 1);
  for (const block of content) {
    if (isImageBlock(block)) {
      if (sendsImages) media += imageTokens;
      continue;
    }
    const bytes = Buffer.byteLength(JSON.stringify(block));
    const sdkPdf = ToolMessage.isInstance(message) && message.name === "read_file"
      && block.type === "file" && block.mimeType === "application/pdf" && typeof block.data === "string";
    textBytes += sdkPdf ? Math.min(bytes, 8192) : bytes;
  }
  return media + textBytes / 2;
}

export function textCost(text: string): number {
  if (!text) return 0;
  let ascii = 0;
  let nonAscii = 0;
  for (const char of text) {
    if (char.codePointAt(0)! < 128) ascii++;
    else nonAscii++;
  }
  return Math.ceil(ascii / 4) + 2 * nonAscii + 8;
}

function jsonCost(value: unknown) {
  if (value == null || Array.isArray(value) && !value.length) return 0;
  return textCost(typeof value === "string" ? value : JSON.stringify(value));
}

export function contextUsage(body: Record<string, unknown>, history: BaseMessage[], memory: string): ContextParts {
  const wireMessages = body.messages ?? body.input;
  const counts: ContextParts = { system: jsonCost(body.instructions) + jsonCost(body.system),
    tools: jsonCost(body.tools), files: wireImageCount(wireMessages) * imageTokens, chat: 0, memory: 0 };
  if (Array.isArray(wireMessages)) {
    for (const message of wireMessages) {
      if (message?.role === "system" || message?.role === "developer") counts.system += jsonCost(message.content);
      if (message?.role === "assistant") counts.chat += jsonCost(message.reasoning_content);
    }
  }
  // The selected memory projection lives inside instructions in all three
  // transports. Extract only that projection; skill instructions stay System.
  counts.memory = Math.min(counts.system, textCost(memory));
  counts.system -= counts.memory;
  const fileReads = new Map<string, "chat" | "files" | "memory">();
  for (const message of history) {
    if (SystemMessage.isInstance(message)) continue; // Already in the wire headers.
    const metadata = message.response_metadata ?? {};
    const source = contextParts.safeParse("desktopContextParts" in metadata ? metadata.desktopContextParts : null);
    if (source.success) {
      for (const kind of Object.keys(counts) as (keyof ContextParts)[]) {
        // Images were counted from the serialized request. Some adapters,
        // including Responses, omit historical assistant image blocks.
        counts[kind] += kind === "files"
          ? Math.max(0, source.data.files - imageCount(message.content) * imageTokens)
          : source.data[kind];
      }
      continue;
    }
    if (AIMessage.isInstance(message)) {
      for (const call of message.tool_calls ?? []) {
        if (!call.id || !["read_file", "read", "grep", "search"].includes(call.name)) continue;
        const path = call.args.file_path ?? call.args.filePath ?? call.args.path;
        const kind = typeof path === "string" && path.startsWith("/conversation/") ? "chat"
          : typeof path === "string" && (path === "/memory" || path.startsWith("/memory/") || path.startsWith("/memories/")) ? "memory" : "files";
        fileReads.set(call.id, kind);
      }
    }
    const kind = "desktopContextKind" in metadata && metadata.desktopContextKind === "memory" ? "memory"
      : ToolMessage.isInstance(message) && message.status !== "error"
        ? fileReads.get(message.tool_call_id) ?? ((message.name === "read_file" || message.name === "read") ? "files" : "chat") : "chat";
    if (typeof message.content === "string") counts[kind] += textCost(message.content);
    else for (const block of message.content) {
      if (isImageBlock(block)) continue;
      if (block.type === "file" || block.type === "document") counts.files += 2048;
      else counts[kind] += jsonCost(block.type === "text" ? block.text : block);
    }
    if (AIMessage.isInstance(message)) counts.chat += jsonCost(message.tool_calls);
  }
  return counts;
}
