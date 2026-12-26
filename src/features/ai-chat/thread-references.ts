const threadUri = /(?<![a-z0-9_])Aier:\/\/threads\/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?![a-z0-9_/-])/gi;

const threadPrefix = "Aier://threads/";

export function threadReferenceLink(id: string) {
  return threadPrefix + id;
}

export function detectThreadReferences(text: string): string[] {
  return [...new Set(Array.from(text.matchAll(threadUri), match => match[0].slice(threadPrefix.length).toLowerCase()))];
}
