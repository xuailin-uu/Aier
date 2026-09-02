import type {
  AiChatMessage,
  AppendAiChatMessageRequest,
  TranslateTextRequest,
  TranslationProviderConfig,
  TranslationProviderKind,
  TranslationResult,
} from "../../lib/ipc/bindings";

type TranslationConversationGateway = {
  appendMessage: (request: AppendAiChatMessageRequest) => Promise<AiChatMessage>;
  translateText: (request: TranslateTextRequest) => Promise<TranslationResult>;
};

type TranslationConversationRequest = TranslateTextRequest & {
  conversationId: string;
};

export type TranslationRegenerationConfig = {
  provider: TranslationProviderKind;
  targetLanguage: string;
};

export function resolveTranslationRegenerationConfig(
  providers: readonly TranslationProviderConfig[],
  currentProvider: TranslationProviderKind | null,
  currentTargetLanguage: string,
  defaultProvider: TranslationProviderKind | null,
  defaultTargetLanguage: string,
): TranslationRegenerationConfig | null {
  const provider = providers.find((candidate) => candidate.provider === currentProvider)
    ?? providers.find((candidate) => candidate.provider === defaultProvider)
    ?? providers[0]
    ?? null;
  if (!provider) return null;
  const targets = provider.capabilities.targetLanguages;
  const targetLanguage = targets.find(
    (language) => language.code === currentTargetLanguage,
  )?.code ?? targets.find(
    (language) => language.code === defaultTargetLanguage,
  )?.code ?? targets[0]?.code ?? "";
  return targetLanguage ? { provider: provider.provider, targetLanguage } : null;
}

export async function appendTranslationExchange(
  gateway: TranslationConversationGateway,
  request: TranslationConversationRequest,
  onMessage: (message: AiChatMessage) => void,
): Promise<void> {
  const userMessage = await gateway.appendMessage({
    conversationId: request.conversationId,
    role: "user",
    generationKind: "translation",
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
    generationKind: "translation",
    content: result.translatedText,
  });
  onMessage(assistantMessage);
}
