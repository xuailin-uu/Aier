const API_KEY_PREFIX_LENGTH = 6;
const API_KEY_SUFFIX_LENGTH = 4;
const API_KEY_MASK = "••••••";

export function maskKeyPreview(apiKey: string): string {
  const characters = Array.from(apiKey);
  if (characters.length <= API_KEY_PREFIX_LENGTH + API_KEY_SUFFIX_LENGTH) return API_KEY_MASK;
  return `${characters.slice(0, API_KEY_PREFIX_LENGTH).join("")}${API_KEY_MASK}${characters.slice(-API_KEY_SUFFIX_LENGTH).join("")}`;
}
