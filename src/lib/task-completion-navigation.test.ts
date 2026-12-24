import { expect, it } from "vitest";
import { taskCompletionDestination } from "./task-completion-navigation";

it("opens the completed agent conversation, cloud workspace or knowledge document", () => {
  expect(taskCompletionDestination({ kind: "agent", conversationId: "thread-a" }))
    .toBe("/ai/chat?notificationConversation=thread-a");
  expect(taskCompletionDestination({ kind: "cloudDocuments" })).toBe("/files/drafts");
  expect(taskCompletionDestination({ kind: "knowledgeDocument", knowledgeBaseId: "base-c", documentId: "doc&c" }))
    .toBe("/ai/knowledge?notificationKnowledgeBase=base-c&notificationDocument=doc%26c");
});
