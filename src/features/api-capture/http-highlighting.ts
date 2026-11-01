import { Decoration, MatchDecorator, ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";

// One matcher also supports HTTP/2 and HTTP/3 start lines, which the bundled
// legacy HTTP grammar treats as invalid without a minor version.
export const httpTokenPattern = /^([!#$%&'*+.^_`|~0-9A-Za-z-]+)([ \t]+)(\S+)([ \t]+)(HTTP\/\d(?:\.\d)?)(?=\s|$)|\b(HTTP\/\d(?:\.\d)?|WebSocket)\b|(^[!#$%&'*+.^_`|~0-9A-Za-z-]+(?=:))|("(?:[^"\\]|\\.)*"(?=\s*:))/gm;
export function httpTokenRanges(match: RegExpExecArray, from = match.index) {
  if (match[1]) {
    const path = from + match[1].length + match[2]!.length;
    const protocol = path + match[3]!.length + match[4]!.length;
    return [
      { from, to: from + match[1].length, className: "capture-http-method" },
      { from: path, to: path + match[3]!.length, className: "capture-http-path" },
      { from: protocol, to: protocol + match[5]!.length, className: "capture-http-protocol" },
    ];
  }
  return [{ from, to: from + match[0].length, className: match[6] ? "capture-http-protocol" : "capture-http-key" }];
}
const matcher = new MatchDecorator({
  regexp: httpTokenPattern,
  maxLength: 8192,
  decorate(add, from, _to, match) {
    for (const token of httpTokenRanges(match, from)) add(token.from, token.to, Decoration.mark({ class: token.className }));
  },
});
export const captureHttpHighlighting = ViewPlugin.fromClass(class {
  decorations;
  constructor(view: EditorView) { this.decorations = matcher.createDeco(view); }
  update(update: ViewUpdate) { this.decorations = matcher.updateDeco(update, this.decorations); }
}, { decorations: value => value.decorations });
