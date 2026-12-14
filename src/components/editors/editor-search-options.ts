import { EditorState, StateEffect, StateField, type ChangeSpec } from "@codemirror/state";
import { getSearchQuery, searchPanelOpen, SearchQuery, setSearchQuery } from "@codemirror/search";

type Range = { from: number; to: number };

export const setSearchScope = StateEffect.define<Range | null>();
export const setPreserveCase = StateEffect.define<boolean>();

export const searchScope = StateField.define<Range | null>({
  create: () => null,
  update(range, tr) {
    if (!searchPanelOpen(tr.state)) return null;
    for (const effect of tr.effects) if (effect.is(setSearchScope)) return effect.value;
    return range && tr.docChanged
      ? { from: tr.changes.mapPos(range.from, -1), to: tr.changes.mapPos(range.to, 1) }
      : range;
  },
});

export const preserveCase = StateField.define<boolean>({
  create: () => false,
  update(value, tr) {
    for (const effect of tr.effects) if (effect.is(setPreserveCase)) return effect.value;
    return value;
  },
});

function insideScope(_match: string, state: EditorState, from: number, to: number) {
  const range = state.field(searchScope);
  return !!range && from >= range.from && to <= range.to;
}

function matchCase(original: string, replacement: string) {
  if (original.toUpperCase() === original.toLowerCase()) return replacement;
  if (original === original.toUpperCase()) return replacement.toUpperCase();
  if (original === original.toLowerCase()) return replacement.toLowerCase();
  if (original[0] === original[0]?.toUpperCase() && original.slice(1) === original.slice(1).toLowerCase()) {
    return replacement.slice(0, 1).toUpperCase() + replacement.slice(1);
  }
  return replacement;
}

export const searchOptions = [
  searchScope,
  preserveCase,
  // The native panel constructs a fresh SearchQuery on every edit. Apply the
  // same range to highlighting, navigation, regex captures and both replacements.
  EditorState.transactionExtender.of(tr => {
    if (!tr.startState.field(searchScope) && !tr.effects.some(effect => effect.is(setSearchScope))) return null;
    const query = getSearchQuery(tr.state);
    const scoped = !!tr.state.field(searchScope);
    if (scoped === (query.test === insideScope)) return null;
    const { test: _test, ...options } = query;
    return { effects: setSearchQuery.of(new SearchQuery(scoped ? { ...options, test: insideScope } : options)) };
  }),
  EditorState.transactionFilter.of(tr => {
    if (!tr.isUserEvent("input.replace") || !tr.docChanged || !tr.startState.field(preserveCase)) return tr;
    // Transform the inserted text after CodeMirror expands regex references.
    // A sequential change keeps this one undo step even if casing changes length.
    const changes: ChangeSpec[] = [];
    tr.changes.iterChanges((start, end, from, to, inserted) => {
      const text = inserted.toString();
      const insert = matchCase(tr.startState.sliceDoc(start, end), text);
      if (insert !== text) changes.push({ from, to, insert });
    }, true);
    return changes.length ? [tr, { sequential: true, changes }] : tr;
  }),
];

const MATCH_LIMIT = 10_000;

export function searchMatches(state: EditorState) {
  const query = getSearchQuery(state);
  const ranges: Range[] = [];
  if (query.valid) {
    const cursor = query.getCursor(state);
    for (let item = cursor.next(); !item.done; item = cursor.next()) {
      if (ranges.length === MATCH_LIMIT) return { ranges, truncated: true };
      const { from, to } = item.value;
      ranges.push({ from, to });
    }
  }
  return { ranges, truncated: false };
}
