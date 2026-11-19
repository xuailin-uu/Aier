import { useCallback, useEffect, useRef, useState } from "react";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { EditorState, type Text } from "@codemirror/state";
import {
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
} from "@codemirror/view";
import {
  AlertTriangle,
  CheckCircle2,
  Circle,
  LoaderCircle,
  Save,
  Search,
  X,
} from "lucide-react";
import { Dialog } from "radix-ui";

import { closeEditorSearchOnEscape, editorSearchAppearance, openEditorSearch, toggleEditorSearch } from "../../components/editors";
import { ConfirmDialog, showSaveSuccessToast } from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import type {
  DirectoryEntry,
  SaveTextFileResponse,
  TextFileEncoding,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";

export type TextEditorOpenRequest = {
  id: number;
  entry: DirectoryEntry;
  remoteSessionId?: string | undefined;
};

type EditorStatus = "loading" | "saved" | "dirty" | "saving" | "error";

type EditorTab = {
  key: string;
  entry: DirectoryEntry;
  remoteSessionId?: string | undefined;
  status: EditorStatus;
  message: string | null;
};

type TextBuffer = {
  state: EditorState;
  savedDocument: Text;
  encoding: TextFileEncoding;
  revision: string;
};

type PendingClose =
  | { type: "tab"; entryRef: string }
  | { type: "window" }
  | null;

type TextEditorDialogProps = {
  request: TextEditorOpenRequest | null;
  onSaved: (entry: DirectoryEntry, response: SaveTextFileResponse) => void;
};

const MAX_OPEN_TEXT_FILES = 12;

const editorTabKey = (entryRef: string, remoteSessionId?: string) =>
  remoteSessionId ? `ssh:${remoteSessionId}:${entryRef}` : `local:${entryRef}`;

const editorTheme = EditorView.theme({
  "&": {
    height: "100%",
    color: "var(--code-foreground)",
    backgroundColor: "var(--code-background)",
    fontSize: "13px",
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

export function TextEditorDialog({ request, onSaved }: TextEditorDialogProps) {
  const [open, setOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [tabs, setTabs] = useState<EditorTab[]>([]);
  const [activeEntryRef, setActiveEntryRef] = useState<string | null>(null);
  const [bufferRevision, setBufferRevision] = useState(0);
  const [pendingClose, setPendingClose] = useState<PendingClose>(null);
  const [message, setMessage] = useState<string | null>(null);
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const viewEntryRef = useRef<string | null>(null);
  const activeEntryRefRef = useRef<string | null>(null);
  const tabsRef = useRef<EditorTab[]>([]);
  const buffersRef = useRef<Map<string, TextBuffer>>(new Map());
  const handledRequestRef = useRef<number | null>(null);
  const loadGenerationRef = useRef(0);
  const focusFrameRef = useRef<number | null>(null);
  const mountedRef = useRef(true);
  const saveActiveRef = useRef<() => void>(() => undefined);
  tabsRef.current = tabs;
  activeEntryRefRef.current = activeEntryRef;

  const updateTab = useCallback(
    (entryRef: string, patch: Partial<Pick<EditorTab, "status" | "message">>) => {
      setTabs((current) =>
        current.map((tab) =>
          tab.key === entryRef ? { ...tab, ...patch } : tab,
        ),
      );
    },
    [],
  );

  const createEditorState = useCallback(
    (entry: DirectoryEntry, content: string, tabKey: string) =>
      EditorState.create({
        doc: content,
        extensions: [
          lineNumbers(),
          highlightActiveLineGutter(),
          highlightSpecialChars(),
          history(),
          drawSelection(),
          highlightActiveLine(),
          highlightSelectionMatches(),
          searchExtension({ top: true, literal: true, caseSensitive: false, regexp: false }),
          editorSearchAppearance(setSearchOpen),
          EditorState.phrases.of({ Find: "搜索", Replace: "替换内容", next: "下一个", previous: "上一个", replace: "替换", "replace all": "全部替换", close: "关闭" }),
          editorTheme,
          EditorView.lineWrapping,
          EditorView.contentAttributes.of({
            "aria-label": `${entry.name} 文本编辑器`,
            spellcheck: "false",
          }),
          keymap.of([
            { key: "Mod-f", scope: "editor search-panel", run: view => { openEditorSearch(view); return true; } },
            {
              key: "Mod-s",
              preventDefault: true,
              run: () => {
                saveActiveRef.current();
                return true;
              },
            },
            ...defaultKeymap,
            ...searchKeymap,
            ...historyKeymap,
          ]),
          EditorView.updateListener.of((update) => {
            if (!update.docChanged) return;
            const buffer = buffersRef.current.get(tabKey);
            if (!buffer) return;
            buffer.state = update.state;
            updateTab(tabKey, {
              status: update.state.doc.eq(buffer.savedDocument) ? "saved" : "dirty",
              message: null,
            });
          }),
        ],
      }),
    [updateTab],
  );

  const destroyView = useCallback(() => {
    if (focusFrameRef.current !== null) cancelAnimationFrame(focusFrameRef.current);
    focusFrameRef.current = null;
    const view = viewRef.current;
    const mountedEntryRef = viewEntryRef.current;
    if (view && mountedEntryRef) {
      const buffer = buffersRef.current.get(mountedEntryRef);
      if (buffer) buffer.state = view.state;
    }
    view?.destroy();
    viewRef.current = null;
    viewEntryRef.current = null;
    setSearchOpen(false);
  }, []);

  const closeWindow = useCallback(() => {
    loadGenerationRef.current += 1;
    destroyView();
    buffersRef.current.clear();
    tabsRef.current = [];
    setTabs([]);
    setActiveEntryRef(null);
    setMessage(null);
    setOpen(false);
  }, [destroyView]);

  const saveActive = useCallback(async () => {
    const entryRef = activeEntryRefRef.current;
    const buffer = entryRef ? buffersRef.current.get(entryRef) : undefined;
    const tab = tabsRef.current.find((item) => item.key === entryRef);
    if (!entryRef || !buffer || !tab || tab.status === "loading" || tab.status === "saving") {
      return;
    }
    if (viewEntryRef.current === entryRef && viewRef.current) {
      buffer.state = viewRef.current.state;
    }
    if (buffer.state.doc.eq(buffer.savedDocument)) return;
    const savingDocument = buffer.state.doc;
    updateTab(entryRef, { status: "saving", message: null });
    try {
      const response = await commandData(
        tab.remoteSessionId
          ? commands.saveRemoteTextFile({
              sessionId: tab.remoteSessionId,
              entryPath: tab.entry.entryRef,
              content: savingDocument.toString(),
              encoding: buffer.encoding,
              expectedRevision: buffer.revision,
            })
          : commands.saveTextFile({
              entryRef: tab.entry.entryRef,
              content: savingDocument.toString(),
              encoding: buffer.encoding,
              expectedRevision: buffer.revision,
            }),
      );
      const current = buffersRef.current.get(entryRef);
      if (!mountedRef.current || current !== buffer) return;
      current.revision = response.revision;
      current.savedDocument = savingDocument;
      updateTab(entryRef, {
        status: current.state.doc.eq(savingDocument) ? "saved" : "dirty",
        message: null,
      });
      onSaved(tab.entry, response);
      showSaveSuccessToast(`已保存 ${tab.entry.name}`);
    } catch (error) {
      if (!mountedRef.current || buffersRef.current.get(entryRef) !== buffer) return;
      updateTab(entryRef, { status: "error", message: errorMessage(error) });
    }
  }, [onSaved, updateTab]);
  saveActiveRef.current = () => void saveActive();

  useEffect(() => {
    if (!request || request.id === handledRequestRef.current || request.entry.isDirectory) return;
    handledRequestRef.current = request.id;
    setOpen(true);
    setMessage(null);
    const tabKey = editorTabKey(request.entry.entryRef, request.remoteSessionId);
    const existing = tabsRef.current.find((tab) => tab.key === tabKey);
    if (existing) {
      setActiveEntryRef(existing.key);
      return;
    }
    if (tabsRef.current.length >= MAX_OPEN_TEXT_FILES) {
      setMessage(`最多同时打开 ${MAX_OPEN_TEXT_FILES} 个文本文件`);
      return;
    }
    const entry = request.entry;
    const nextTabs = [
      ...tabsRef.current,
      {
        key: tabKey,
        entry,
        remoteSessionId: request.remoteSessionId,
        status: "loading" as const,
        message: null,
      },
    ];
    tabsRef.current = nextTabs;
    setTabs(nextTabs);
    setActiveEntryRef(tabKey);
    const loadGeneration = loadGenerationRef.current;
    const readCommand = request.remoteSessionId
      ? commands.readRemoteTextFile({
          sessionId: request.remoteSessionId,
          entryPath: entry.entryRef,
        })
      : commands.readTextFile({ entryRef: entry.entryRef });
    void commandData(readCommand)
      .then((content) => {
        if (
          !mountedRef.current
          || loadGenerationRef.current !== loadGeneration
          || !tabsRef.current.some((tab) => tab.key === tabKey)
        ) return;
        const state = createEditorState(entry, content.content, tabKey);
        buffersRef.current.set(tabKey, {
          state,
          savedDocument: state.doc,
          encoding: content.encoding,
          revision: content.revision,
        });
        setBufferRevision((current) => current + 1);
        updateTab(tabKey, { status: "saved", message: null });
      })
      .catch((error) => {
        if (
          mountedRef.current
          && loadGenerationRef.current === loadGeneration
          && tabsRef.current.some((tab) => tab.key === tabKey)
        ) {
          updateTab(tabKey, { status: "error", message: errorMessage(error) });
        }
      });
  }, [createEditorState, request, updateTab]);

  useEffect(() => {
    if (!open) {
      destroyView();
      return;
    }
    const host = hostRef.current;
    const entryRef = activeEntryRef;
    const buffer = entryRef ? buffersRef.current.get(entryRef) : undefined;
    if (!host || !entryRef || !buffer) {
      if (viewRef.current) destroyView();
      return;
    }
    const view = viewRef.current;
    if (!view) {
      viewRef.current = new EditorView({ state: buffer.state, parent: host });
      viewEntryRef.current = entryRef;
    } else if (viewEntryRef.current !== entryRef) {
      const previous = viewEntryRef.current
        ? buffersRef.current.get(viewEntryRef.current)
        : undefined;
      if (previous) previous.state = view.state;
      view.setState(buffer.state);
      viewEntryRef.current = entryRef;
    }
    if (focusFrameRef.current !== null) cancelAnimationFrame(focusFrameRef.current);
    focusFrameRef.current = requestAnimationFrame(() => {
      focusFrameRef.current = null;
      viewRef.current?.focus();
    });
  }, [activeEntryRef, bufferRevision, destroyView, open]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      destroyView();
      buffersRef.current.clear();
    };
  }, [destroyView]);

  const closeTab = useCallback(
    (entryRef: string) => {
      const currentTabs = tabsRef.current;
      const index = currentTabs.findIndex((tab) => tab.key === entryRef);
      if (index < 0) return;
      if (viewEntryRef.current === entryRef && viewRef.current) {
        const buffer = buffersRef.current.get(entryRef);
        if (buffer) buffer.state = viewRef.current.state;
      }
      buffersRef.current.delete(entryRef);
      const nextTabs = currentTabs.filter((tab) => tab.key !== entryRef);
      if (nextTabs.length === 0) {
        closeWindow();
        return;
      }
      tabsRef.current = nextTabs;
      setTabs(nextTabs);
      if (activeEntryRefRef.current === entryRef) {
        const next = nextTabs[Math.min(index, nextTabs.length - 1)];
        setActiveEntryRef(next?.key ?? null);
      }
    },
    [closeWindow],
  );

  const requestCloseTab = (entryRef: string) => {
    const buffer = buffersRef.current.get(entryRef);
    if (buffer && !buffer.state.doc.eq(buffer.savedDocument)) {
      setPendingClose({ type: "tab", entryRef });
      return;
    }
    closeTab(entryRef);
  };

  const requestCloseWindow = () => {
    const hasUnsaved = [...buffersRef.current.values()].some(
      (buffer) => !buffer.state.doc.eq(buffer.savedDocument),
    );
    if (hasUnsaved) {
      setPendingClose({ type: "window" });
      return;
    }
    closeWindow();
  };

  const activeTab = tabs.find((tab) => tab.key === activeEntryRef) ?? null;
  const hasActiveBuffer = Boolean(
    activeEntryRef && buffersRef.current.has(activeEntryRef),
  );
  const activeCanSave = hasActiveBuffer
    && (activeTab?.status === "dirty" || activeTab?.status === "error");
  const activeBufferError = activeTab?.message
    && buffersRef.current.has(activeTab.key)
    ? activeTab.message
    : null;

  return (
    <>
      <Dialog.Root
        modal={false}
        open={open}
        onOpenChange={(next) => !next && requestCloseWindow()}
      >
        <Dialog.Portal>
          <Dialog.Content
            className="dialog-content text-editor-dialog terminal-dialog"
            onEscapeKeyDown={closeEditorSearchOnEscape}
            onOpenAutoFocus={(event) => event.preventDefault()}
            onInteractOutside={(event) => event.preventDefault()}
          >
            <header className="text-editor__heading">
              <div>
                <Dialog.Title>文本编辑器</Dialog.Title>
                <Dialog.Description title={activeTab?.entry.displayPath}>
                  {activeTab?.entry.displayPath ?? "双击文件可继续添加编辑标签"}
                </Dialog.Description>
              </div>
              <div className="text-editor__actions">
                <button
                  className="icon-button"
                  type="button"
                  title={searchOpen ? "关闭搜索" : "搜索文本（Ctrl+F）"}
                  aria-label={searchOpen ? "关闭搜索" : "搜索文本"}
                  aria-expanded={searchOpen}
                  disabled={!hasActiveBuffer}
                  onClick={() => { if (viewRef.current) toggleEditorSearch(viewRef.current); }}
                >
                  {searchOpen ? <X size={16} /> : <Search size={16} />}
                </button>
                <button
                  className="icon-button"
                  type="button"
                  title="保存（Ctrl+S）"
                  aria-label="保存当前文件"
                  disabled={!activeCanSave}
                  onClick={() => void saveActive()}
                >
                  <Save size={16} />
                </button>
                <button
                  className="icon-button"
                  type="button"
                  title="关闭编辑器"
                  aria-label="关闭文本编辑器"
                  onClick={requestCloseWindow}
                >
                  <X size={17} />
                </button>
              </div>
            </header>

            <div className="text-editor__tabs" role="tablist" aria-label="已打开的文本文件">
              {tabs.map((tab) => (
                <div
                  className={`text-editor-tab${tab.key === activeEntryRef ? " is-active" : ""}`}
                  key={tab.key}
                  title={tab.entry.displayPath}
                >
                  <button
                    className="text-editor-tab__select"
                    type="button"
                    role="tab"
                    aria-selected={tab.key === activeEntryRef}
                    onClick={() => setActiveEntryRef(tab.key)}
                  >
                    <EditorStatusIcon status={tab.status} />
                    <span>{tab.entry.name}</span>
                  </button>
                  <button
                    className="text-editor-tab__close"
                    type="button"
                    aria-label={`关闭 ${tab.entry.name}`}
                    onClick={() => requestCloseTab(tab.key)}
                  >
                    <X size={13} />
                  </button>
                </div>
              ))}
            </div>

            {(message || activeBufferError) && (
              <div className="text-editor__message" role="status">
                {message ?? activeBufferError}
              </div>
            )}
            <div className="text-editor__surface">
              <div className="text-editor__codemirror" ref={hostRef} />
              {activeTab?.status === "loading" && (
                <div className="text-editor__state"><LoaderCircle className="is-spinning" />正在读取文件…</div>
              )}
              {activeTab?.status === "error" && !buffersRef.current.has(activeTab.key) && (
                <div className="text-editor__state is-error">
                  <AlertTriangle />
                  <strong>无法打开文件</strong>
                  <span>{activeTab.message}</span>
                </div>
              )}
            </div>
            <footer className="text-editor__statusbar">
              <span>{activeTab ? statusLabel(activeTab.status) : "未打开文件"}</span>
              <span>UTF-8 · Ctrl+F 搜索 · Ctrl+S 保存</span>
            </footer>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
      <ConfirmDialog
        open={pendingClose !== null}
        contentClassName="terminal-dialog"
        title="放弃未保存的更改？"
        description={pendingClose?.type === "window" ? "编辑器中仍有未保存文件，关闭后更改将丢失。" : "该文件仍有未保存更改，关闭标签后将无法恢复。"}
        confirmLabel="放弃更改"
        onOpenChange={(next) => !next && setPendingClose(null)}
        onConfirm={() => {
          const pending = pendingClose;
          setPendingClose(null);
          if (pending?.type === "window") closeWindow();
          else if (pending?.type === "tab") closeTab(pending.entryRef);
        }}
      />
    </>
  );
}

function EditorStatusIcon({ status }: { status: EditorStatus }) {
  const label = statusLabel(status);
  const className = `text-editor-tab__status is-${status}`;
  if (status === "loading" || status === "saving") {
    return <LoaderCircle className={`${className} is-spinning`} aria-label={label} />;
  }
  if (status === "saved") return <CheckCircle2 className={className} aria-label={label} />;
  if (status === "dirty") return <Circle className={className} aria-label={label} />;
  return <AlertTriangle className={className} aria-label={label} />;
}

function statusLabel(status: EditorStatus): string {
  switch (status) {
    case "loading":
      return "正在读取";
    case "saved":
      return "已保存";
    case "dirty":
      return "有未保存更改";
    case "saving":
      return "正在保存";
    case "error":
      return "操作失败";
  }
}
