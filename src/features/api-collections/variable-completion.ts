import { autocompletion, completionKeymap, type CompletionContext } from "@codemirror/autocomplete";
import { Decoration, EditorView, MatchDecorator, ViewPlugin, hoverTooltip, keymap } from "@codemirror/view";
import type { Extension } from "@codemirror/state";
export type VariableSuggestion = { name: string; example: string; description: string; secret: boolean; source: string };
export function variableDetails(item: VariableSuggestion) {
  const dom = document.createElement("div"); dom.className = "collection-variable-details";
  const title = document.createElement("strong"); title.textContent = `[${item.name}]`;
  const example = document.createElement("code"); example.textContent = item.secret ? "••••（受保护值）" : item.example || "（空值）";
  const description = document.createElement("p"); description.textContent = item.description;
  dom.append(title, example, description); return dom;
}
export function collectionVariableExtension(getItems: () => readonly VariableSuggestion[]): Extension {
  let items = getItems(); let names = new Set(items.map(item => `[${item.name}]`));
  const matcher = new MatchDecorator({ regexp: /\[[^\[\]\r\n]+\]/g, maxLength: 8192, decoration: match => names.has(match[0]) ? Decoration.mark({ class: "collection-variable-reference" }) : null });
  return [
    ViewPlugin.fromClass(class {
      decorations;
      constructor(view: EditorView) { this.decorations = matcher.createDeco(view); }
      update(update: Parameters<typeof matcher.updateDeco>[0]) {
        const changed = items !== getItems();
        if (changed) { items = getItems(); names = new Set(items.map(item => `[${item.name}]`)); }
        this.decorations = changed ? matcher.createDeco(update.view) : matcher.updateDeco(update, this.decorations);
      }
    }, { decorations: plugin => plugin.decorations }),
    autocompletion({ override: [(context: CompletionContext) => {
      const match = context.matchBefore(/\[[^\[\]\r\n]*$/);
      if (!match && !context.explicit) return null;
      const query = match?.text.slice(1).toLocaleLowerCase() ?? "";
      const options = getItems().filter(item => item.name.toLocaleLowerCase().includes(query)).map(item => ({ label: `[${item.name}]`, detail: item.source, type: "variable", info: () => variableDetails(item), apply: `[${item.name}]` }));
      return { from: match?.from ?? context.pos, to: context.pos + (context.state.sliceDoc(context.pos, context.pos + 1) === "]" ? 1 : 0), options, filter: false };
    }], defaultKeymap: false, icons: false, maxRenderedOptions: 30, optionClass: () => "collection-variable-option" }),
    keymap.of(completionKeymap),
    hoverTooltip((view, pos) => {
      const line = view.state.doc.lineAt(pos);
      for (const match of line.text.matchAll(/\[[^\[\]\r\n]+\]/g)) {
        const start = line.from + match.index;
        if (pos < start || pos > start + match[0].length) continue;
        const item = getItems().find(item => `[${item.name}]` === match[0]);
        if (item) return { pos: start, end: start + match[0].length, above: true, create: () => ({ dom: variableDetails(item) }) };
      }
      return null;
    }),
    EditorView.theme({
      ".collection-variable-reference": { backgroundColor: "var(--collection-variable-background)", color: "var(--collection-variable-foreground)", borderRadius: "var(--radius-xs)" },
      ".cm-tooltip": { backgroundColor: "var(--menu-background)", color: "var(--menu-foreground)", border: "1px solid var(--popover-border)", borderRadius: "var(--radius-sm)", boxShadow: "var(--shadow-popover)", zIndex: "var(--z-popover)" },
      ".cm-tooltip-autocomplete > ul": { fontFamily: "var(--font-mono)", maxHeight: "var(--collection-grid-max-height)", minWidth: "var(--collection-variable-menu-width)" },
      ".cm-tooltip-autocomplete > ul > li[aria-selected], .cm-tooltip-autocomplete > ul > li:hover": { color: "var(--menu-item-hover-foreground)", background: "var(--menu-item-hover-background)" },
      ".cm-completionInfo": { whiteSpace: "normal", maxWidth: "var(--collection-variable-menu-width)" },
    }),
  ];
}
