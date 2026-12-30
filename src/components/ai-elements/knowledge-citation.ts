import { Marked, type Token, type TokenizerAndRendererExtension } from "marked";

// The details panel must count the same inline tokens as the reply renderer.
// A regex over raw Markdown would also count examples inside code and links.
export const knowledgeCitationExtension: TokenizerAndRendererExtension = {
  name: "knowledgeNumber",
  level: "inline",
  start(source) {
    const at = source.indexOf("[K");
    return at < 0 ? undefined : at;
  },
  tokenizer(source) {
    if (this.lexer.state.inLink) return;
    const match = /^\[K([1-9]\d*)\](?!\(|:|\[(?!K\d+\]))/u.exec(source);
    if (match) return { type: "knowledgeNumber", raw: match[0], text: match[1] };
  },
  renderer(token) {
    return '<a href="#knowledge-number">' + token.raw + '</a>';
  },
};

export function knowledgeCitationNumbers(markdown: string) {
  const numbers = new Set<number>();
  const parser = new Marked({ extensions: [knowledgeCitationExtension] });
  parser.walkTokens(parser.lexer(markdown), token => {
    if (token.type === "knowledgeNumber") numbers.add(Number(token.text));
  });
  return numbers;
}

// The host verifies leading [K…] markers. Reorder only parsed inline tokens,
// leaving source offsets, code, links and the stored reply untouched.
function placeAfterClaim(tokens: Token[]) {
  if (!tokens.some(token => token.type === "knowledgeNumber")) return;
  const output: Token[] = [];
  const pending: Token[] = [];
  let atStart = true;
  const flush = () => {
    output.push(...pending);
    pending.length = 0;
  };
  for (const token of tokens) {
    if (token.type === "knowledgeNumber" && atStart) {
      pending.push(token);
      continue;
    }
    if (token.type === "br") {
      flush();
      atStart = true;
    } else if (token.type === "text" && !token.tokens) {
      const text: string = token.text;
      if (pending.length) {
        const boundary = /[。！？!?；;]+[”’」』】）]*|\.(?=\s|$)|(?=\n)/u.exec(text);
        if (boundary) {
          const end = boundary.index + boundary[0].length;
          if (end) output.push({ ...token, raw: text.slice(0, end), text: text.slice(0, end) });
          flush();
          if (end < text.length) output.push({ ...token, raw: text.slice(end), text: text.slice(end) });
          atStart = !text.slice(end).trim() || /[。！？!?；;.\n]\s*$/u.test(text);
          continue;
        }
      }
      if (text.trim() || text.includes("\n")) atStart = /[。！？!?；;.\n]\s*$/u.test(text);
    } else {
      atStart = false;
    }
    output.push(token);
  }
  flush();
  tokens.length = 0;
  for (const token of output) tokens.push(token);
}

export function positionKnowledgeCitations(token: Token) {
  if (token.type === "table") {
    for (const row of [token.header, ...token.rows]) for (const cell of row) placeAfterClaim(cell.tokens);
  } else if ("tokens" in token && token.tokens && ["paragraph", "heading", "text", "strong", "em", "del"].includes(token.type)) {
    placeAfterClaim(token.tokens);
  }
}
