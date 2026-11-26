import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { ChatMessageToolbar } from "./ChatMessageToolbar";
import type { AiChatMessage } from "../../lib/ipc/bindings";

const message: AiChatMessage = {
  id: "reply", conversationId: "chat", sequence: 2, role: "assistant", generationKind: "chat",
  status: "failed", content: "", agentFailureCode: "ai.network_failed", attachments: [], toolCalls: [],
  webSearch: null, contextCompression: false, createdAt: "2026-11-26T01:00:00Z", updatedAt: "2026-11-26T01:00:05Z",
  usage: { inputTokens: null, outputTokens: null, contextLimit: null, trimmedTurns: 0 },
};
const props = { message, latest: true, busy: false, copied: false, retranslating: false, onCopy() {}, onRegenerate() {} };

it("无正文的失败消息可复制原因、重新生成，历史消息仍可复制", () => {
  const html = renderToStaticMarkup(<ChatMessageToolbar {...props} />);
  expect(html).toContain('aria-label="复制消息"');
  expect(html).toContain('aria-label="重新生成消息"');
  expect(html).not.toContain("disabled");
  expect(renderToStaticMarkup(<ChatMessageToolbar {...props} latest={false} />)).not.toContain("重新生成");
  expect(renderToStaticMarkup(<ChatMessageToolbar {...props} message={{ ...message, status: "streaming" }} />)).toBe("");
});
