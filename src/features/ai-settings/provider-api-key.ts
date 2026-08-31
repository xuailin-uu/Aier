const API_KEY_PREFIX_LENGTH = 6;
const API_KEY_SUFFIX_LENGTH = 4;
const API_KEY_MASK = "••••••";

export function formatProviderApiKeyPreview(apiKey: string): string {
  if (apiKey.length <= API_KEY_PREFIX_LENGTH + API_KEY_SUFFIX_LENGTH) return apiKey;
  return `${apiKey.slice(0, API_KEY_PREFIX_LENGTH)}${API_KEY_MASK}${apiKey.slice(-API_KEY_SUFFIX_LENGTH)}`;
}
