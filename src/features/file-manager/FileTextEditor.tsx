import { useCallback, useEffect, useRef, useState } from "react";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import {
  HighlightStyle,
  LanguageDescription,
  syntaxHighlighting,
} from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { Compartment, EditorState } from "@codemirror/state";
import {
  highlightSelectionMatches,
  openSearchPanel,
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
} from "@codemirror/view";
import { useQuery } from "@tanstack/react-query";
import { tags } from "@lezer/highlight";
import {
  ClipboardPaste,
  Copy,
  LoaderCircle,
  Save,
  Scissors,
  Search,
  TextSelect,
} from "lucide-react";
import { toast } from "sonner";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "../../components/ui";
import type {
  DirectoryEntry,
  SaveTextFileResponse,
  TextFileEncoding,
} from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { fileCommandData, fileErrorMessage } from "./ipc";

type EditorStatus = "saved" | "dirty" | "saving" | "error";

type FileTextEditorProps = {
  entry: DirectoryEntry;
  onSaved: (entryRef: string, response: SaveTextFileResponse) => void;
};

const editorTheme = EditorView.theme({
  "&": {
    height: "100%",
    color: "var(--code-foreground)",
    backgroundColor: "var(--code-background)",
    fontSize: "12px",
  },
  ".cm-scroller": {
    fontFamily: "var(--font-mono)",
    lineHeight: "1.55",
  },
  ".cm-content": {
    caretColor: "var(--terminal-cursor)",
  },
  ".cm-cursor, .cm-dropCursor": {
    borderLeftColor: "var(--terminal-cursor)",
  },
  ".cm-gutters": {
    color: "var(--muted-foreground)",
    backgroundColor: "var(--muted)",
    borderRightColor: "var(--border)",
  },
  ".cm-activeLine, .cm-activeLineGutter": {
    backgroundColor: "var(--accent)",
  },
  ".cm-selectionBackground": {
    backgroundColor: "var(--selection) !important",
  },
  "&.cm-focused": {
    outline: "none",
  },
});

const editorHighlightStyle = HighlightStyle.define([
  { tag: [tags.keyword, tags.operatorKeyword], color: "var(--primary)" },
  { tag: [tags.string, tags.inserted], color: "var(--success)" },
  { tag: [tags.number, tags.bool, tags.atom, tags.url], color: "var(--info)" },
  {
    tag: [tags.typeName, tags.className, tags.namespace],
    color: "color-mix(in oklab, var(--warning) 65%, var(--foreground))",
  },
  { tag: [tags.comment, tags.meta], color: "var(--muted-foreground)", fontStyle: "italic" },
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
  close: "关闭",
});

export function FileTextEditor({ entry, onSaved }: FileTextEditorProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const savedContentRef = useRef("");
  const encodingRef = useRef<TextFileEncoding | null>(null);
  const revisionRef = useRef<string | null>(null);
  const activeEntryRef = useRef(entry.entryRef);
  const savingRef = useRef(false);
  const saveRef = useRef<() => void>(() => undefined);
  const [status, setStatus] = useState<EditorStatus>("saved");
  const [hasSelection, setHasSelection] = useState(false);
  const [editorReady, setEditorReady] = useState(false);
  activeEntryRef.current = entry.entryRef;

  const textQuery = useQuery({
    queryKey: ["file-text-editor", entry.entryRef],
    queryFn: () => fileCommandData(commands.readTextFile({ entryRef: entry.entryRef })),
    retry: false,
    gcTime: 0,
  });

  const save = useCallback(async () => {
    const view = viewRef.current;
    const encoding = encodingRef.current;
    const revision = revisionRef.current;
    if (!view || !encoding || !revision || savingRef.current) return;
    const content = view.state.doc.toString();
    if (content === savedContentRef.current) return;

    const savingEntryRef = entry.entryRef;
    savingRef.current = true;
    setStatus("saving");
    try {
      const response = await fileCommandData(commands.saveTextFile({
        entryRef: entry.entryRef,
        content,
        encoding,
        expectedRevision: revision,
      }));
      savingRef.current = false;
      onSaved(savingEntryRef, response);
      toast.success(`已保存 ${entry.name}`);
      if (activeEntryRef.current !== savingEntryRef) return;
      revisionRef.current = response.revision;
      savedContentRef.current = content;
      setStatus(viewRef.current?.state.doc.toString() === content ? "saved" : "dirty");
    } catch (error) {
      savingRef.current = false;
      if (activeEntryRef.current === savingEntryRef) setStatus("error");
      toast.error(fileErrorMessage(error));
    }
  }, [entry.entryRef, entry.name, onSaved]);
  saveRef.current = () => void save();

  useEffect(() => {
    const host = hostRef.current;
    const content = textQuery.data;
    if (!host || !content) return;

    savedContentRef.current = content.content;
    encodingRef.current = content.encoding;
    revisionRef.current = content.revision;
    setStatus("saved");
    setHasSelection(false);
    setEditorReady(false);
    const languageCompartment = new Compartment();

    const state = EditorState.create({
      doc: content.content,
      extensions: [
        lineNumbers(),
        highlightActiveLineGutter(),
        highlightSpecialChars(),
        history(),
        drawSelection(),
        highlightActiveLine(),
        highlightSelectionMatches(),
        searchExtension({ top: true, literal: true }),
        searchPhrases,
        languageCompartment.of([]),
        syntaxHighlighting(editorHighlightStyle),
        editorTheme,
        EditorView.lineWrapping,
        EditorView.contentAttributes.of({
          "aria-label": `${entry.name} 文件编辑器`,
          spellcheck: "false",
        }),
        keymap.of([
          {
            key: "Mod-s",
            preventDefault: true,
            run: () => {
              saveRef.current();
              return true;
            },
          },
          ...defaultKeymap,
          ...searchKeymap,
          ...historyKeymap,
        ]),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) {
            const nextContent = update.state.doc.toString();
            if (!savingRef.current) {
              setStatus(nextContent === savedContentRef.current ? "saved" : "dirty");
            }
          }
          if (update.selectionSet || update.docChanged) {
            const selection = update.state.selection.main;
            setHasSelection(selection.from !== selection.to);
          }
        }),
      ],
    });
    const view = new EditorView({ state, parent: host });
    viewRef.current = view;
    setEditorReady(true);
    let disposed = false;
    const language = LanguageDescription.matchFilename(languages, entry.name);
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
      if (viewRef.current === view) {
        viewRef.current = null;
        setEditorReady(false);
      }
    };
  }, [entry.name, textQuery.data]);

  const selectedText = () => {
    const view = viewRef.current;
    if (!view) return "";
    const selection = view.state.selection.main;
    return view.state.sliceDoc(selection.from, selection.to);
  };

  const copySelection = async (cut: boolean) => {
    const view = viewRef.current;
    const text = selectedText();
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

  const selectAll = () => {
    const view = viewRef.current;
    if (!view) return;
    view.dispatch({ selection: { anchor: 0, head: view.state.doc.length } });
    view.focus();
  };

  const openSearch = () => {
    const view = viewRef.current;
    if (!view) return;
    openSearchPanel(view);
    view.focus();
  };

  const statusLabel = status === "dirty"
    ? "有未保存更改"
    : status === "saving"
      ? "正在保存…"
      : status === "error"
        ? "保存失败"
        : "已保存";

  return (
    <div className="file-text-editor">
      <div className="file-text-editor__toolbar">
        <span role="status" aria-live="polite" data-status={status}>{statusLabel}</span>
        <div>
          <button
            className="icon-button"
            type="button"
            title="搜索和替换（Ctrl+F）"
            aria-label="搜索和替换"
            disabled={!editorReady}
            onClick={openSearch}
          >
            <Search size={15} />
          </button>
          <button
            className="button button--primary file-text-editor__save"
            type="button"
            disabled={status !== "dirty" && status !== "error"}
            onClick={() => void save()}
          >
            {status === "saving" ? <LoaderCircle className="is-spinning" size={14} /> : <Save size={14} />}
            保存
          </button>
        </div>
      </div>
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div className="file-text-editor__surface">
            <div className="file-text-editor__codemirror" ref={hostRef} />
            {textQuery.isPending && (
              <div className="file-preview-placeholder" role="status">
                <LoaderCircle className="is-spinning" size={24} />
                <span>正在打开编辑器…</span>
              </div>
            )}
            {textQuery.isError && (
              <div className="file-preview-placeholder file-preview-placeholder--error" role="alert">
                <span>{fileErrorMessage(textQuery.error)}</span>
              </div>
            )}
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent>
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
        </ContextMenuContent>
      </ContextMenu>
    </div>
  );
}
