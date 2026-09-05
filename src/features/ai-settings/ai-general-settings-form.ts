export const DEFAULT_CONTEXT_COMPRESSION_MAX_TOKENS = 8_000;
export const MIN_CONTEXT_COMPRESSION_MAX_TOKENS = 256;
export const MAX_CONTEXT_COMPRESSION_MAX_TOKENS = 32_768;

export function parseContextCompressionMaxTokens(value: string): number | null {
  const parsed = Number(value);
  if (
    !Number.isInteger(parsed)
    || parsed < MIN_CONTEXT_COMPRESSION_MAX_TOKENS
    || parsed > MAX_CONTEXT_COMPRESSION_MAX_TOKENS
  ) {
    return null;
  }
  return parsed;
}
