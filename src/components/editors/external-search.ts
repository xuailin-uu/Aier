import { Decoration, MatchDecorator, ViewPlugin, type ViewUpdate } from "@codemirror/view";

/** Literal, viewport-bounded matches for a search input owned by the caller. */
export function externalSearchHighlights(query: string) {
  if (!query) return [];
  const matcher = new MatchDecorator({
    regexp: new RegExp(query.slice(0, 256).replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi"),
    decoration: Decoration.mark({ class: "cm-external-search-match" }),
  });
  return ViewPlugin.fromClass(class {
    decorations;
    constructor(view: import("@codemirror/view").EditorView) { this.decorations = matcher.createDeco(view); }
    update(update: ViewUpdate) { this.decorations = matcher.updateDeco(update, this.decorations); }
  }, { decorations: value => value.decorations });
}
