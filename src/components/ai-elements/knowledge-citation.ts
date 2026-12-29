import { Marked, type TokenizerAndRendererExtension } from "marked";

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
