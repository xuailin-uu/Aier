import type { TaskCompletionTarget } from "./ipc/bindings";

export const taskCompletionActivatedEvent = "task-completion-activated";
export const notificationConversationParam = "notificationConversation";
export const notificationTeamParam = "notificationTeam";
export const notificationGenerationParam = "notificationGeneration";
export const notificationMessageParam = "notificationMessage";
export const notificationTaskParam = "notificationTask";
export const notificationKnowledgeBaseParam = "notificationKnowledgeBase";
export const notificationDocumentParam = "notificationDocument";

export function taskCompletionDestination(target: TaskCompletionTarget): string {
  switch (target.kind) {
    case "agent": {
      const search = new URLSearchParams({ [notificationConversationParam]: target.conversationId });
      return "/ai/chat?" + search;
    }
    case "team": {
      const search = new URLSearchParams({
        [notificationTeamParam]: target.roomId,
        [notificationGenerationParam]: String(target.generation),
        [notificationMessageParam]: target.messageId,
      });
      if (target.taskId) search.set(notificationTaskParam, target.taskId);
      return "/ai/chat?" + search;
    }
    case "knowledgeDocument": {
      const search = new URLSearchParams({
        [notificationKnowledgeBaseParam]: target.knowledgeBaseId,
        [notificationDocumentParam]: target.documentId,
      });
      return "/ai/knowledge?" + search;
    }
    case "cloudDocuments":
      return "/files/drafts";
  }
}
