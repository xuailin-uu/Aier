import { useEffect, useEffectEvent, useState, type KeyboardEvent } from "react";
import { memoryPreferencesChanged, useChatPreferences, type ChatPreferences } from "../../stores/chat-preferences";
import { predictionSource, requestPrediction, type Turn } from "./next-message";

type Key = Pick<KeyboardEvent, "key" | "shiftKey" | "ctrlKey" | "altKey" | "metaKey">;

export function isSendKey(event: Key, mode: ChatPreferences["sendKey"]) {
  return event.key === "Enter" && !event.shiftKey && !event.altKey && !event.metaKey
    && (mode === "enter" || event.ctrlKey);
}

export function useComposerPreferences(
  messages: readonly Turn[], enabled: boolean, setInput: (value: string) => void,
  modelId: string | undefined, conversationId: string | null,
) {
  const { sendKey, predictions, showContext } = useChatPreferences();
  const [result, setResult] = useState<{ key: string; text: string | null } | null>(null);
  const [memoryRevision, setMemoryRevision] = useState(0);
  useEffect(() => {
    const invalidate = () => setMemoryRevision(revision => revision + 1);
    window.addEventListener(memoryPreferencesChanged, invalidate);
    return () => window.removeEventListener(memoryPreferencesChanged, invalidate);
  }, []);
  const reply = messages.at(-1);
  // Regeneration updates the same stored reply in place.
  const key = predictions && enabled && modelId && reply?.role === "assistant" && reply.status === "completed"
    ? JSON.stringify([conversationId, modelId, reply.id, reply.updatedAt, memoryRevision]) : null;
  const sourceForReply = useEffectEvent(() => predictionSource(messages, conversationId));
  const resolved = key !== null && result?.key === key;
  useEffect(() => {
    if (!key || !modelId || resolved) return;
    const source = sourceForReply();
    if (source) return requestPrediction(source, modelId, text => setResult({ key, text }));
  }, [key, modelId, resolved]);
  const suggestion = resolved ? result.text : null;

  function handleSuggestion(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (!suggestion || !key || event.currentTarget.value || event.nativeEvent.isComposing
      || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey
      || (event.key !== "Tab" && event.key !== "Escape")) return false;
    event.preventDefault();
    setResult({ key, text: null });
    if (event.key === "Tab") setInput(suggestion);
    return true;
  }

  return {
    showContext, sendKey, handleSuggestion,
    placeholder: suggestion ? suggestion + "   ·   Tab 接受" : null,
  };
}
