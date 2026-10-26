import { EditorState, StateEffect, StateField, Text, type Extension } from "@codemirror/state";
import { invertedEffects } from "@codemirror/commands";

/** Keep untouched separators verbatim, and use the first separator for new lines.
 * The extra document is a persistent Text tree: undo shares unchanged text,
 * rather than retaining a full string for every keystroke. */
export function preservedLineEndings(initial: string): { extension: Extension; read: (state: EditorState) => string } {
  const separator = initial.match(/\r\n|\r|\n/)?.[0] ?? "\n";
  const restore = StateEffect.define<Text>();
  const field = StateField.define<Text>({
    create: () => Text.of(initial.split("\n")),
    update(value, transaction) {
      const restored = transaction.effects.filter(effect => effect.is(restore)).at(-1);
      if (restored) return restored.value;
      if (!transaction.docChanged) return value;
      const original = value.toString();
      let raw = 0, normalized = 0;
      const offset = (position: number) => {
        while (normalized < position) {
          if (original[raw] === "\r" && original[raw + 1] === "\n") raw++;
          raw++; normalized++;
        }
        return raw;
      };
      const edits: Array<{ from: number; to: number; insert: Text }> = [];
      transaction.changes.iterChanges((from, to, _fromB, _toB, inserted) => {
        edits.push({ from: offset(from), to: offset(to), insert: Text.of(inserted.toString().replaceAll("\n", separator).split("\n")) });
      });
      for (let index = edits.length - 1; index >= 0; index--) {
        const edit = edits[index]!;
        value = value.replace(edit.from, edit.to, edit.insert);
      }
      return value;
    },
  });
  return {
    extension: [field, invertedEffects.of(transaction => transaction.docChanged ? [restore.of(transaction.startState.field(field))] : [])],
    read: state => state.field(field).toString(),
  };
}
