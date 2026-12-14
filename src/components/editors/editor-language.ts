import { HighlightStyle, LanguageDescription, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { Compartment, type Extension } from "@codemirror/state";
import { ViewPlugin } from "@codemirror/view";
import { tags } from "@lezer/highlight";

const editorHighlightStyle = HighlightStyle.define([
  { tag: [tags.keyword, tags.operatorKeyword, tags.tagName], color: "var(--editor-code-keyword)" },
  { tag: [tags.function(tags.variableName), tags.standard(tags.variableName)], color: "var(--editor-code-call)" },
  { tag: [tags.string, tags.inserted], color: "var(--success)" },
  { tag: [tags.number, tags.bool, tags.atom, tags.url], color: "var(--info)" },
  {
    tag: [tags.typeName, tags.className, tags.namespace, tags.propertyName, tags.attributeName],
    color: "color-mix(in oklab, var(--warning) 65%, var(--foreground))",
  },
  {
    tag: [tags.comment, tags.meta],
    color: "var(--muted-foreground)",
    fontStyle: "italic",
  },
  { tag: [tags.heading, tags.strong], fontWeight: "bold" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.invalid, color: "var(--destructive)" },
]);

export function fileLanguage(fileName: string) {
  const name = fileName.split(/[\\/]/).pop() ?? fileName;
  const direct = LanguageDescription.matchFilename(languages, name);
  if (direct) return direct;
  const normalized = name.toLowerCase();
  if (/^\.(bashrc|bash_profile|profile|zshrc|zprofile)$|\.zsh$/.test(normalized)) {
    return LanguageDescription.matchFilename(languages, "script.sh");
  }
  return LanguageDescription.matchFilename(languages, normalized);
}

/** Load only the active file's parser. Switching buffers destroys the pending
 * plugin, so a late import cannot reconfigure another file in the same view. */
export function fileSyntax(fileName: string): Extension {
  const language = fileLanguage(fileName);
  const highlighting = syntaxHighlighting(editorHighlightStyle);
  if (!language) return highlighting;
  if (language.support) return [highlighting, language.support];

  const parser = new Compartment();
  const loader = ViewPlugin.define(view => {
    let disposed = false;
    void language.load().then(support => {
      if (!disposed) view.dispatch({ effects: parser.reconfigure(support) });
    }, () => {
      // A missing optional parser must leave the document editable as plain text.
    });
    return { destroy() { disposed = true; } };
  });
  return [highlighting, parser.of(loader)];
}
