import { useMemo, useState, type KeyboardEvent } from "react";
import { useChatPreferences, type ChatPreferences } from "../../stores/chat-preferences";
import { predictNextMessage, type Turn } from "./next-message";

export { predictNextMessage } from "./next-message";

type Key = Pick<KeyboardEvent, "key" | "shiftKey" | "ctrlKey" | "altKey" | "metaKey">;

export function isSendKey(event: Key, mode: ChatPreferences["sendKey"]) {
  return event.key === "Enter" && !event.shiftKey && !event.altKey && !event.metaKey
    && (mode === "enter" || event.ctrlKey);
}

export function useComposerPreferences(messages: readonly Turn[], enabled: boolean, setInput: (value: string) => void) {
  const { sendKey, predictions, showContext } = useChatPreferences();
  const [dismissed, setDismissed] = useState<string | null>(null);
  const lastId = messages.at(-1)?.id;
  const suggestion = useMemo(() => enabled && predictions && dismissed !== lastId
    ? predictNextMessage(messages) : null, [enabled, predictions, messages, dismissed, lastId]);

  function handleSuggestion(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (!suggestion || !lastId || event.currentTarget.value || event.nativeEvent.isComposing
      || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey
      || (event.key !== "Tab" && event.key !== "Escape")) return false;
    event.preventDefault();
    setDismissed(lastId);
    if (event.key === "Tab") setInput(suggestion);
    return true;
  }

  return {
    showContext, sendKey, handleSuggestion,
    placeholder: suggestion ? suggestion + "   ·   Tab 接受" : null,
  };
}
