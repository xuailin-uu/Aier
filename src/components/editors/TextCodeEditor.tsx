import { editorSearchAppearance, openEditorSearch, toggleEditorSearch } from "./editor-search";
import { externalSearchHighlights } from "./external-search";
import { preservedLineEndings } from "./preserved-line-endings";
import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import {
  defaultKeymap,
  history,
  historyKeymap,
  isolateHistory,
  redo,
  redoDepth,
  undo,
  undoDepth,
} from "@codemirror/commands";
import {
  HighlightStyle,
  LanguageDescription,
  syntaxHighlighting,
} from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { Compartment, EditorState, type Extension } from "@codemirror/state";
import {
  findNext,
  findPrevious,
  getSearchQuery,
  SearchQuery,
  setSearchQuery,
  highlightSelectionMatches,
  search as searchExtension,
  searchKeymap,
} from "@codemirror/search";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  placeholder as editorPlaceholder,
} from "@codemirror/view";
import { tags } from "@lezer/highlight";
import {
  Braces,
  ClipboardPaste,
  Copy,
  Redo2,
  Play,
  Search,
  X,
  Scissors,
  TextSelect,
  Trash2,
  Undo2,
} from "lucide-react";
import { toast } from "sonner";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "../ui";
import "./text-code-editor.css";

export type TextEditorMetrics = {
  column: number;
  length: number;
  lines: number;
  row: number;
  selectionLength: number;
};

export type TextCodeEditorHandle = {
  focus: () => void;
  refresh: () => void;
  openSearch: () => void;
  nextSearchResult: (backward?: boolean) => void;
  undo: () => void;
  redo: () => void;
  replaceDocument: (value: string, expectedValue: string) => boolean;
};

type TextCodeEditorProps = {
  extensions?: Extension;
  onCompletionRequest?: (view: EditorView) => void;
  singleLine?: boolean;
  placeholder?: string | undefined;
  value?: string;
  externalSearch?: string;
  onSearchRequest?: () => void;
  onSearchOpenChange?: (open: boolean) => void;
  readOnly?: boolean;
  appearance?: "default" | "document";
  ariaLabel: string;
  fileName: string;
  initialValue: string;
  preserveLineEndings?: boolean;
  onChange: (value: string) => void;
  onMetricsChange?: (metrics: TextEditorMetrics) => void;
  onReadyChange?: (ready: boolean) => void;
  onHistoryChange?: (canUndo: boolean, canRedo: boolean) => void;
  showHistoryInMenu?: boolean;
  onSave: () => void;
  onExecute?: () => void;
  onExecuteSelection?: (sql: string) => void;
  maxLength?: number;
  historyDepth?: number;
  historyByteLimit?: number;
  acceptChange?: (value: string) => boolean;
  onLimitExceeded?: () => void;
};

const DEFAULT_EDITOR_FONT_SIZE = 12;
const MIN_EDITOR_FONT_SIZE = 9;
const MAX_EDITOR_FONT_SIZE = 24;

const editorFontSizeThemes = Array.from(
  { length: MAX_EDITOR_FONT_SIZE - MIN_EDITOR_FONT_SIZE + 1 },
  (_, index) => {
    const fontSize = MIN_EDITOR_FONT_SIZE + index;
    return EditorView.theme({ "&": { fontSize: `${fontSize}px` } });
  },
);

function editorFontSizeTheme(fontSize: number): Extension {
  return editorFontSizeThemes[fontSize - MIN_EDITOR_FONT_SIZE]
    ?? [];
}

const editorTheme = EditorView.theme({
  "&": {
    height: "100%",
    color: "var(--code-foreground)",
    backgroundColor: "var(--code-background)",
  },
  ".cm-scroller": {
    fontFamily: "var(--font-mono)",
    lineHeight: "1.55",
  },
  ".cm-content": { caretColor: "var(--terminal-cursor)" },
  ".cm-placeholder": { color: "var(--input-placeholder-foreground)", opacity: "1" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--terminal-cursor)" },
  ".cm-gutters": {
    color: "var(--muted-foreground)",
    backgroundColor: "var(--muted)",
    borderRightColor: "var(--border)",
  },
  ".cm-activeLine": { backgroundColor: "var(--code-active-line-background, var(--accent))" },
  ".cm-activeLineGutter": { backgroundColor: "var(--code-active-line-gutter-background, var(--accent))" },
  ".cm-selectionBackground": { backgroundColor: "var(--selection) !important" },
  "&.cm-focused": { outline: "none" },
});

const editorHighlightStyle = HighlightStyle.define([
  { tag: [tags.keyword, tags.operatorKeyword], color: "var(--primary)" },
  { tag: [tags.string, tags.inserted], color: "var(--success)" },
  { tag: [tags.number, tags.bool, tags.atom, tags.url], color: "var(--info)" },
  {
    tag: [tags.typeName, tags.className, tags.namespace],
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

const searchPhrases = EditorState.phrases.of({
  Find: "搜索",
  Replace: "替换内容",
  next: "下一个",
  previous: "上一个",
  replace: "替换",
  "replace all": "全部替换",
  close: "关闭",
});

function editorMetrics(view: EditorView): TextEditorMetrics {
  const selection = view.state.selection.main;
  const line = view.state.doc.lineAt(selection.head);
  return {
    row: line.number,
    column: selection.head - line.from + 1,
    length: view.state.doc.length,
    lines: view.state.doc.lines,
    selectionLength: Math.abs(selection.to - selection.from),
  };
}

export const TextCodeEditor = forwardRef<TextCodeEditorHandle, TextCodeEditorProps>(
  function TextCodeEditor(
    { extensions, onCompletionRequest, singleLine = false, placeholder, value, externalSearch, onSearchRequest, onSearchOpenChange, readOnly = false, appearance = "default", preserveLineEndings = false, ariaLabel, fileName, initialValue, onChange, onMetricsChange, onReadyChange, onHistoryChange, showHistoryInMenu = true, onSave, onExecute, onExecuteSelection, maxLength, historyDepth, historyByteLimit, acceptChange, onLimitExceeded },
    forwardedRef,
  ) {
    const hostRef = useRef<HTMLDivElement>(null);
    const viewRef = useRef<EditorView | null>(null);
    const searchCompartment = useRef<Compartment | null>(null);
    const searchOpenChangeRef = useRef(onSearchOpenChange);
    searchOpenChangeRef.current = onSearchOpenChange;
    const searchRequestRef = useRef(onSearchRequest);
    searchRequestRef.current = onSearchRequest;
    const onChangeRef = useRef(onChange);
    const onMetricsChangeRef = useRef(onMetricsChange);
    const onReadyChangeRef = useRef(onReadyChange);
    const onHistoryChangeRef = useRef(onHistoryChange);
    const onSaveRef = useRef(onSave);
    const onExecuteRef = useRef(onExecute);
    const onLimitExceededRef = useRef(onLimitExceeded);
    const acceptChangeRef = useRef(acceptChange);
    acceptChangeRef.current = acceptChange;
    const [localSearchOpen, setLocalSearchOpen] = useState(false);
    const [hasSelection, setHasSelection] = useState(false);
    const [canUndo, setCanUndo] = useState(false);
    const [canRedo, setCanRedo] = useState(false);
    onChangeRef.current = onChange;
    onMetricsChangeRef.current = onMetricsChange;
    onReadyChangeRef.current = onReadyChange;
    onHistoryChangeRef.current = onHistoryChange;
    onSaveRef.current = onSave;
    onExecuteRef.current = onExecute;
    onLimitExceededRef.current = onLimitExceeded;

    useImperativeHandle(forwardedRef, () => ({
      focus: () => viewRef.current?.focus(),
      refresh: () => viewRef.current?.dispatch({}),
      undo: () => { if (viewRef.current) undo(viewRef.current); },
      redo: () => { if (viewRef.current) redo(viewRef.current); },
      replaceDocument: (value, expectedValue) => {
        const view = viewRef.current;
        if (!view || view.state.readOnly || view.state.doc.toString() !== expectedValue) return false;
        view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: value }, annotations: isolateHistory.of("full") });
        view.focus();
        return view.state.doc.toString() === value;
      },
      openSearch: () => {
        if (searchRequestRef.current) { searchRequestRef.current(); return; }
        const view = viewRef.current;
        if (!view) return;
        toggleEditorSearch(view);
      },
      nextSearchResult: (backward = false) => {
        const view = viewRef.current;
        if (view && getSearchQuery(view.state).valid) (backward ? findPrevious : findNext)(view);
      },
    }), []);

    useEffect(() => {
      const host = hostRef.current;
      if (!host) return;
      const languageCompartment = new Compartment();
      const externalSearchCompartment = new Compartment();
      searchCompartment.current = externalSearchCompartment;
      const fontSizeCompartment = new Compartment();
      let editorFontSize = DEFAULT_EDITOR_FONT_SIZE;
      const lineEndings = preserveLineEndings ? preservedLineEndings(initialValue) : null;
      const navigateExternalSearch = (view: EditorView, backward = false) => {
        if (!searchRequestRef.current) return false;
        if (!getSearchQuery(view.state).valid) searchRequestRef.current();
        else (backward ? findPrevious : findNext)(view);
        return true;
      };
      const historyCompartment = new Compartment();
      let historyBytes = 0;
      let historyReset = false;
      let disposed = false;
      const state = EditorState.create({
        doc: initialValue,
        extensions: [
          ...(placeholder ? [editorPlaceholder(placeholder)] : []),
          ...(lineEndings ? [lineEndings.extension] : []),
          EditorState.readOnly.of(readOnly),
          EditorView.editable.of(!readOnly),
          ...(singleLine ? [] : [lineNumbers(), highlightActiveLineGutter()]),
          ...(singleLine ? [EditorState.transactionFilter.of(transaction => transaction.newDoc.lines > 1 ? [] : transaction)] : []),
          highlightSpecialChars(),
          historyCompartment.of(history({ minDepth: historyDepth ?? 100 })),
          EditorState.transactionExtender.of(transaction => {
            if (!historyByteLimit || !transaction.docChanged) return null;
            transaction.changes.iterChanges((from, to, _from, _to, inserted) => { historyBytes += ((to - from) + inserted.length) * 8 + 512; });
            if (historyBytes < historyByteLimit) return null;
            historyBytes = 0; historyReset = true;
            return { effects: historyCompartment.reconfigure([]) };
          }),
          EditorState.transactionFilter.of((transaction) => {
            if (readOnly && transaction.docChanged) return [];
            if (maxLength !== undefined && transaction.newDoc.length > maxLength) { onLimitExceededRef.current?.(); return []; }
            if (transaction.docChanged && acceptChangeRef.current && !acceptChangeRef.current(lineEndings ? lineEndings.read(transaction.state) : transaction.newDoc.toString())) { onLimitExceededRef.current?.(); return []; }
            return transaction;
          }),
          drawSelection(),
          highlightActiveLine(),
          highlightSelectionMatches(),
          searchExtension({ top: true, literal: true, caseSensitive: false, regexp: false }),
          editorSearchAppearance(open => { setLocalSearchOpen(open); searchOpenChangeRef.current?.(open); }),
          searchPhrases,
          externalSearchCompartment.of([]),
          ...(extensions ? [extensions] : []),
          languageCompartment.of([]),
          fontSizeCompartment.of(editorFontSizeTheme(editorFontSize)),
          syntaxHighlighting(editorHighlightStyle),
          editorTheme,
          ...(singleLine ? [] : [EditorView.lineWrapping]),
          EditorView.contentAttributes.of({ "aria-label": ariaLabel, spellcheck: "false", ...(readOnly ? { tabindex: "0" } : {}) }),
          EditorView.domEventHandlers({
            wheel(event, view) {
              if (!event.ctrlKey || event.deltaY === 0) return false;
              event.preventDefault();
              const nextFontSize = Math.min(
                MAX_EDITOR_FONT_SIZE,
                Math.max(
                  MIN_EDITOR_FONT_SIZE,
                  editorFontSize + (event.deltaY < 0 ? 1 : -1),
                ),
              );
              if (nextFontSize !== editorFontSize) {
                editorFontSize = nextFontSize;
                view.dispatch({
                  effects: fontSizeCompartment.reconfigure(editorFontSizeTheme(editorFontSize)),
                });
                view.requestMeasure();
              }
              return true;
            },
          }),
          keymap.of([
            { key: "Mod-f", scope: "editor search-panel", run: view => { if (searchRequestRef.current) searchRequestRef.current(); else openEditorSearch(view); return true; } },
            { key: "F3", run: view => navigateExternalSearch(view), shift: view => navigateExternalSearch(view, true) },
            { key: "Mod-g", run: view => navigateExternalSearch(view), shift: view => navigateExternalSearch(view, true) },
            { key: "Mod-Enter", run: () => { if (!onExecuteRef.current) return false; onExecuteRef.current(); return true; } },
            {
              key: "Mod-s",
              preventDefault: !singleLine,
              run: () => {
                if (singleLine) return false;
                onSaveRef.current();
                return true;
              },
            },
            ...(singleLine ? defaultKeymap.filter(binding => !binding.key?.includes("Enter")) : defaultKeymap),
            ...searchKeymap,
            ...historyKeymap,
          ]),
          EditorView.updateListener.of((update) => {
            if (historyReset) { historyReset = false; queueMicrotask(() => { if (!disposed && viewRef.current === update.view) update.view.dispatch({ effects: historyCompartment.reconfigure(history({ minDepth: historyDepth ?? 100 })) }); }); }
            if (update.docChanged) onChangeRef.current(lineEndings ? lineEndings.read(update.state) : update.state.doc.toString());
            if (update.docChanged || update.selectionSet) {
              const selection = update.state.selection.main;
              setHasSelection(selection.from !== selection.to);
              setCanUndo(undoDepth(update.state) > 0);
              setCanRedo(redoDepth(update.state) > 0);
              onHistoryChangeRef.current?.(undoDepth(update.state) > 0, redoDepth(update.state) > 0);
              onMetricsChangeRef.current?.(editorMetrics(update.view));
            }
          }),
        ],
      });
      const view = new EditorView({ state, parent: host });
      viewRef.current = view;
      onReadyChangeRef.current?.(true);
      onHistoryChangeRef.current?.(false, false);
      onMetricsChangeRef.current?.(editorMetrics(view));
      const language = LanguageDescription.matchFilename(languages, fileName);
      if (language) {
        void language.load().then((support) => {
          if (!disposed && viewRef.current === view) {
            view.dispatch({ effects: languageCompartment.reconfigure(support) });
          }
        }).catch(() => undefined);
      }
      return () => {
        disposed = true;
        view.destroy();
        onReadyChangeRef.current?.(false);
        searchOpenChangeRef.current?.(false);
        if (viewRef.current === view) viewRef.current = null;
      };
    }, [ariaLabel, fileName, maxLength, historyDepth, historyByteLimit, readOnly, preserveLineEndings, singleLine, extensions]);

    useEffect(() => {
      const view = viewRef.current; const compartment = searchCompartment.current;
      if (externalSearch === undefined || !view || !compartment) return;
      const query = externalSearch.slice(0, 256);
      view.dispatch({ selection: { anchor: 0 }, effects: [compartment.reconfigure(externalSearchHighlights(query)), setSearchQuery.of(new SearchQuery({ search: query, literal: true }))] });
      if (query) findNext(view);
    }, [externalSearch, ariaLabel, fileName, maxLength, historyDepth, historyByteLimit, readOnly, preserveLineEndings, singleLine, extensions]);

    useEffect(() => {
      const view = viewRef.current;
      if (value === undefined || !view || value === view.state.doc.toString()) return;
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: value } });
    }, [value]);

    const selectionText = () => {
      const view = viewRef.current;
      if (!view) return "";
      const selection = view.state.selection.main;
      return view.state.sliceDoc(selection.from, selection.to);
    };

    const copySelection = async (cut: boolean) => {
      const view = viewRef.current;
      const text = selectionText();
      if (!view || !text) return;
      try {
        await navigator.clipboard.writeText(text);
        if (cut) {
          const selection = view.state.selection.main;
          view.dispatch({ changes: { from: selection.from, to: selection.to, insert: "" } });
        }
        view.focus();
      } catch {
        toast.error("无法访问系统剪贴板");
      }
    };

    const paste = async () => {
      const view = viewRef.current;
      if (!view) return;
      try {
        const text = await navigator.clipboard.readText();
        const selection = view.state.selection.main;
        view.dispatch({
          changes: { from: selection.from, to: selection.to, insert: text },
          selection: { anchor: selection.from + text.length },
        });
        view.focus();
      } catch {
        toast.error("无法读取系统剪贴板");
      }
    };

    const deleteSelection = () => {
      const view = viewRef.current;
      if (!view) return;
      const selection = view.state.selection.main;
      if (selection.from === selection.to) return;
      view.dispatch({
        changes: { from: selection.from, to: selection.to, insert: "" },
        selection: { anchor: selection.from },
      });
      view.focus();
    };

    const selectAll = () => {
      const view = viewRef.current;
      if (!view) return;
      view.dispatch({ selection: { anchor: 0, head: view.state.doc.length } });
      view.focus();
    };

    return (
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div className={`${appearance === "document" ? "text-code-editor text-code-editor--document" : "text-code-editor"}${singleLine ? " text-code-editor--single-line" : ""}`} ref={hostRef} data-inline-search={!singleLine && !onSearchOpenChange && !onSearchRequest || undefined} style={{ width: "100%", height: "100%" }}>
            {!singleLine && !onSearchOpenChange && !onSearchRequest && <button type="button" className="icon-button text-code-editor__search-toggle" aria-label={localSearchOpen ? "关闭搜索" : readOnly ? "搜索" : "搜索和替换"} title={localSearchOpen ? "关闭搜索" : readOnly ? "搜索（Ctrl+F）" : "搜索和替换（Ctrl+F）"} aria-expanded={localSearchOpen} onClick={() => { if (viewRef.current) toggleEditorSearch(viewRef.current); }}>{localSearchOpen ? <X size={16} /> : <Search size={16} />}</button>}
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent>
          {onExecuteSelection && hasSelection && <><ContextMenuItem onSelect={() => { const text = selectionText(); if (text.trim()) onExecuteSelection(text); }}><Play size={14} />运行此命令</ContextMenuItem><ContextMenuSeparator /></>}
          {onCompletionRequest && !readOnly && <><ContextMenuItem onSelect={() => { const view = viewRef.current; if (view) { view.focus(); onCompletionRequest(view); } }}><Braces size={14} />变量联想</ContextMenuItem><ContextMenuSeparator /></>}
          {showHistoryInMenu && <><ContextMenuItem disabled={!canUndo} onSelect={() => viewRef.current && undo(viewRef.current)}>
            <Undo2 size={14} /> 撤销
          </ContextMenuItem>
          <ContextMenuItem disabled={!canRedo} onSelect={() => viewRef.current && redo(viewRef.current)}>
            <Redo2 size={14} /> 重做
          </ContextMenuItem>
          <ContextMenuSeparator /></>}
          <ContextMenuItem disabled={!hasSelection} onSelect={() => void copySelection(false)}>
            <Copy size={14} /> 复制
          </ContextMenuItem>
          <ContextMenuItem disabled={!hasSelection} onSelect={() => void copySelection(true)}>
            <Scissors size={14} /> 剪切
          </ContextMenuItem>
          <ContextMenuItem onSelect={() => void paste()}>
            <ClipboardPaste size={14} /> 粘贴
          </ContextMenuItem>
          <ContextMenuSeparator />
          <ContextMenuItem onSelect={selectAll}>
            <TextSelect size={14} /> 全选
          </ContextMenuItem>
          <ContextMenuSeparator />
          <ContextMenuItem variant="destructive" disabled={!hasSelection} onSelect={deleteSelection}>
            <Trash2 size={14} /> 删除
          </ContextMenuItem>
        </ContextMenuContent>
      </ContextMenu>
    );
  },
);
