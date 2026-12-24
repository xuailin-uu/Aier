const threadUri = /(?<![a-z0-9_])Aier:\/\/threads\/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?![a-z0-9_/-])/gi;

export function detectThreadReferences(text: string): string[] {
  return [...new Set(Array.from(text.matchAll(threadUri), match => match[0].slice("Aier://threads/".length).toLowerCase()))];
}
