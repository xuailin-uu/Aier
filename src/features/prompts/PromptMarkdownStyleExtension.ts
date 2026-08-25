import type { Ctx } from "@milkdown/kit/ctx";
import { editorViewCtx, type Editor } from "@milkdown/kit/core";
import { $markSchema, $remark } from "@milkdown/kit/utils";
import remarkDirective from "remark-directive";

import {
  normalizePromptBackgroundColor,
  normalizePromptTextColor,
  promptStyleDirectiveName,
  type PromptBackgroundColor,
  type PromptTextColor,
} from "../../components/markdown/promptMarkdownStyle";

export type PromptStyleSelection = {
  backgroundColor: PromptBackgroundColor | null;
  color: PromptTextColor | null;
};

export type PromptStyleProperty = keyof PromptStyleSelection;

const promptStyleRemark = $remark(
  "promptStyleDirective",
  () => remarkDirective,
  {},
);

export const promptStyleSchema = $markSchema("promptStyle", () => ({
  attrs: {
    backgroundColor: { default: null, validate: "string|null" },
    color: { default: null, validate: "string|null" },
  },
  inclusive: false,
  parseDOM: [{
    tag: "span[data-prompt-style]",
    getAttrs: (element) => {
      if (!(element instanceof HTMLElement)) return false;
      return {
        backgroundColor: normalizePromptBackgroundColor(
          element.dataset.promptBackgroundColor,
        ),
        color: normalizePromptTextColor(element.dataset.promptTextColor),
      };
    },
  }],
  toDOM: (mark) => {
    const color = normalizePromptTextColor(mark.attrs.color);
    const backgroundColor = normalizePromptBackgroundColor(mark.attrs.backgroundColor);
    return ["span", {
      "data-prompt-style": "true",
      ...(color ? { "data-prompt-text-color": color } : {}),
      ...(backgroundColor ? { "data-prompt-background-color": backgroundColor } : {}),
    }, 0];
  },
  parseMarkdown: {
    match: (node) => node.type === "textDirective" && node.name === promptStyleDirectiveName,
    runner: (state, node, markType) => {
      const attributes = typeof node.attributes === "object" && node.attributes !== null
        ? node.attributes as Record<string, unknown>
        : {};
      const color = normalizePromptTextColor(attributes.color);
      const backgroundColor = normalizePromptBackgroundColor(attributes.background);
      if (!color && !backgroundColor) {
        if (node.children) state.next(node.children);
        return;
      }
      state.openMark(markType, { backgroundColor, color });
      if (node.children) state.next(node.children);
      state.closeMark(markType);
    },
  },
  toMarkdown: {
    match: (mark) => mark.type.name === "promptStyle",
    runner: (state, mark) => {
      const color = normalizePromptTextColor(mark.attrs.color);
      const backgroundColor = normalizePromptBackgroundColor(mark.attrs.backgroundColor);
      state.withMark(mark, "textDirective", undefined, {
        name: promptStyleDirectiveName,
        attributes: {
          ...(color ? { color } : {}),
          ...(backgroundColor ? { background: backgroundColor } : {}),
        },
      });
    },
  },
}));

export function promptStyleFeature(editor: Editor): void {
  editor.use(promptStyleRemark).use(promptStyleSchema);
}

function styleAtSelection(ctx: Ctx): PromptStyleSelection {
  const view = ctx.get(editorViewCtx);
  const markType = promptStyleSchema.type(ctx);
  const { from, to } = view.state.selection;
  let style: PromptStyleSelection = { backgroundColor: null, color: null };

  view.state.doc.nodesBetween(from, Math.max(from, to), (node) => {
    if (!node.isText) return true;
    const mark = markType.isInSet(node.marks);
    if (mark) {
      style = {
        backgroundColor: normalizePromptBackgroundColor(mark.attrs.backgroundColor),
        color: normalizePromptTextColor(mark.attrs.color),
      };
    }
    return false;
  });

  return style;
}

export function getPromptStyleSelection(ctx: Ctx): PromptStyleSelection {
  return styleAtSelection(ctx);
}

export function hasPromptStyleSelection(ctx: Ctx): boolean {
  const style = styleAtSelection(ctx);
  return Boolean(style.color || style.backgroundColor);
}

export function applyPromptStyle(
  editor: Editor,
  property: PromptStyleProperty,
  value: PromptTextColor | PromptBackgroundColor | null,
): void {
  editor.action((ctx) => {
    const view = ctx.get(editorViewCtx);
    const markType = promptStyleSchema.type(ctx);
    const { from, to, empty } = view.state.selection;
    if (empty) return;

    const transaction = view.state.tr.removeMark(from, to, markType);
    view.state.doc.nodesBetween(from, to, (node, position) => {
      if (!node.isText) return true;
      const existing = markType.isInSet(node.marks);
      const next: PromptStyleSelection = {
        backgroundColor: normalizePromptBackgroundColor(existing?.attrs.backgroundColor),
        color: normalizePromptTextColor(existing?.attrs.color),
        [property]: value,
      };
      if (!next.color && !next.backgroundColor) return false;

      const start = Math.max(from, position);
      const end = Math.min(to, position + node.nodeSize);
      if (start < end) transaction.addMark(start, end, markType.create(next));
      return false;
    });
    view.dispatch(transaction.scrollIntoView());
    view.focus();
  });
}

export function resetPromptStyle(editor: Editor): void {
  editor.action((ctx) => {
    const view = ctx.get(editorViewCtx);
    const { from, to, empty } = view.state.selection;
    if (empty) return;
    view.dispatch(view.state.tr.removeMark(from, to, promptStyleSchema.type(ctx)).scrollIntoView());
    view.focus();
  });
}
