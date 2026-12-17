import { commands, type AiFileSource } from "../../lib/ipc/bindings";
import { fileDrag } from "../../lib/chat-drag";
import { commandData } from "../local-terminal/ipc";
import { inferAttachmentMediaType } from "./attachment-media-type";
import type { ChatArtifact } from "./chat-artifacts";

export function decodedFile(name: string, data: string, mime = "") {
  const raw = atob(data);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  let type = inferAttachmentMediaType(name, mime);
  if (type === "application/octet-stream") {
    try {
      if (bytes.includes(0)) throw new Error();
      new TextDecoder("utf-8", { fatal: true }).decode(bytes);
      type = "text/plain";
    } catch {
      type = "application/x-toolbox-binary";
    }
  }
  return new File([bytes], name, { type });
}

export async function scopedFile(name: string, source: AiFileSource) {
  return decodedFile(name, await commandData(commands.readAiDropFile(source)));
}

export async function storedFile(attachmentId: string) {
  const file = await commandData(commands.readAiChatAttachment({ attachmentId }));
  return decodedFile(file.fileName, file.dataBase64, file.mediaType);
}

export function artifactDrag({ name, source, conversationId, messageId, path }: ChatArtifact) {
  return fileDrag(name, async () => {
    if (source.kind === "attachment") return storedFile(source.id);
    if (source.kind === "legacy") return new File([source.text], name, { type: "text/plain" });
    const data = await commandData(commands.readAiAgentArtifactBytes(conversationId, messageId, source.callId, path));
    return decodedFile(name, data);
  });
}

export async function imageFile(url: string, label: string) {
  const data = url.startsWith("https://")
    ? await commandData(commands.readAiDropImage(url, crypto.randomUUID()))
    : url;
  const match = data?.match(/^data:image\/(png|jpeg|webp|gif);base64,/iu);
  if (!match || !data) throw new Error("无法读取图片原件，请检查图片格式或链接。");
  const extension = match[1]!.toLowerCase().replace("jpeg", "jpg");
  const stem = label.split(/[\\/]/u).at(-1)?.replace(/\.(png|jpe?g|webp|gif)$/iu, "").replace(/[<>:"|?*\r\n]/gu, "_") || "image";
  return decodedFile(stem + "." + extension, data.slice(match[0].length), "image/" + match[1]);
}
