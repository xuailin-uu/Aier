import type {
  AiChatMessage,
  AppendAiChatMessageRequest,
  TranslateTextRequest,
  TranslationResult,
} from "../../lib/ipc/bindings";

type TranslationConversationGateway = {
  appendMessage: (request: AppendAiChatMessageRequest) => Promise<AiChatMessage>;
  translateText: (request: TranslateTextRequest) => Promise<TranslationResult>;
};

type TranslationConversationRequest = TranslateTextRequest & {
  conversationId: string;
};

export async function appendTranslationExchange(
  gateway: TranslationConversationGateway,
  request: TranslationConversationRequest,
  onMessage: (message: AiChatMessage) => void,
): Promise<void> {
  const userMessage = await gateway.appendMessage({
    conversationId: request.conversationId,
    role: "user",
    content: request.text,
  });
  onMessage(userMessage);

  const result = await gateway.translateText({
    provider: request.provider,
    targetLanguage: request.targetLanguage,
    text: request.text,
  });
  const assistantMessage = await gateway.appendMessage({
    conversationId: request.conversationId,
    role: "assistant",
    content: result.translatedText,
  });
  onMessage(assistantMessage);
}
