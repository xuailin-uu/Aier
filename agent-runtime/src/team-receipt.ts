import { createHash } from "node:crypto";

type Payload = { messages?: unknown; input?: unknown; contents?: unknown; request?: { contents?: unknown } };

function suppliedText(body: unknown): string[] {
  if (typeof body === "string") return [body];
  if (!Array.isArray(body)) return [];
  return body.flatMap(part => typeof part?.text === "string" ? [part.text as string] : []);
}

export function teamSourceProof(raw: string) {
  if (!raw.includes("teamSourceId")) return undefined;
  let body: Payload;
  try { body = JSON.parse(raw) as Payload; } catch { return undefined; }
  const messages = body.messages ?? body.input ?? body.contents ?? body.request?.contents;
  if (!Array.isArray(messages)) return undefined;
  for (let i = messages.length - 1; i >= 0; i--) {
    const message = messages[i];
    if (message?.role !== "user") continue;
    for (const value of suppliedText(message.content ?? message.parts)) {
      if (!value.includes("teamSourceId")) continue;
      for (const line of value.split("\n")) {
        if (!line.includes('"teamSourceId"')) continue;
        try {
          const data = JSON.parse(line) as { teamSourceId?: unknown; request?: unknown };
          if (typeof data.teamSourceId === "string" && typeof data.request === "string") {
            return createHash("sha256").update(data.teamSourceId).update("\n").update(data.request).digest("hex");
          }
        } catch { continue; }
      }
    }
  }
  return undefined;
}
