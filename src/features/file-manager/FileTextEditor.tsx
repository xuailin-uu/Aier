import { editorPosition } from "../../lib/editor-position";
import type { ExplorerHandoff } from "../../lib/ipc/bindings";
import { useWorkspaceActivity, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { FileMarkupPreview, MarkupToggle, supportsMarkup } from "../../components/editors/FileMarkupPreview";
import { useCallback, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Info, LoaderCircle, Redo2, Save, Search, Undo2, X } from "lucide-react";
import { toast } from "sonner";

import {
  TextCodeEditor,
  type TextCodeEditorHandle,
} from "../../components/editors";
import {
  Glimpse, GlimpseTrigger, GlimpseContent,
  severeToastClassName,
  showSaveSuccessToast,
} from "../../components/ui";
import type {
  DirectoryEntry,
  SaveTextFileResponse,
  TextFileContent,
  TextFileEncoding,
} from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { fileCommandData, fileErrorMessage } from "./ipc";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { FileManagerIcon } from "./FileManagerIcon";
import { WorkbookPreview } from "./WorkbookPreview";
import { formatFileSize, formatModifiedAt } from "./model";

type EditorStatus = "saved" | "dirty" | "saving" | "error";

export type EditorFormat = "text" | "csv";

type FileTextEditorProps = {
  position: ExplorerHandoff;
  entry: DirectoryEntry;
  format: EditorFormat;
  onHoldChange: (format: EditorFormat | null) => void;
  revealButton: ReactNode;
  onSaved: (entryRef: string, response: SaveTextFileResponse) => void;
};

export function FileTextEditor({ position, entry, format, onHoldChange, onSaved, revealButton }: FileTextEditorProps) {
  const csv = format === "csv";
  const visible = useWorkspaceActivity();
  const editorRef = useRef<TextCodeEditorHandle>(null);
  const contentRef = useRef("");
  const savedContentRef = useRef("");
  const encodingRef = useRef<TextFileEncoding | null>(null);
  const revisionRef = useRef<string | null>(null);
  const [opened, setOpened] = useState<TextFileContent | null>(null);
  const saveTaskRef = useRef<Promise<void> | null>(null);
  const [discardGeneration, setDiscardGeneration] = useState(0);
  const [status, setStatus] = useState<EditorStatus>("saved");
  const canPreview = csv || supportsMarkup(entry.name);
  const [preview, setPreview] = useState(canPreview && (position.editor?.entryRef !== entry.entryRef || position.editor.preview));
  const [searchOpen, setSearchOpen] = useState(false);
  const [editorReady, setEditorReady] = useState(false);
  const [historyState, setHistoryState] = useState({ canUndo: false, canRedo: false });

  const textQuery = useQuery({
    queryKey: ["file-text-editor", entry.entryRef],
    queryFn: () => fileCommandData(commands.readTextFile({ entryRef: entry.entryRef })),
    enabled: visible && !opened,
    retry: false,
    gcTime: 0,
    staleTime: Infinity,
    // A focus/reconnect refetch must never replace a manually edited buffer.
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });

  // Initialize the buffer once. Only a successful explicit save may advance
  // expectedRevision, including when the query cache is invalidated externally.
  useLayoutEffect(() => {
    const data = textQuery.data;
    if (!data || opened) return;
    contentRef.current = data.content;
    savedContentRef.current = data.content;
    encodingRef.current = data.encoding;
    revisionRef.current = data.revision;
    setOpened(data);
  }, [opened, textQuery.data]);

  const interactive = searchOpen || historyState.canUndo || historyState.canRedo;
  useWorkspaceTabLease("/files/explorer", interactive);
  useLayoutEffect(() => {
    onHoldChange(interactive || status !== "saved" ? format : null);
  }, [format, interactive, onHoldChange, status]);
  const cursor = useMemo(() => {
    const revision = opened?.revision;
    if (!revision) return null;
    if (position.editor?.entryRef === entry.entryRef && position.editor.revision === revision)
      return position.editor;
    return { entryRef: entry.entryRef, revision, anchor: 0, head: 0, scrollTop: 0, scrollLeft: 0, preview: false };
  }, [entry.entryRef, position, opened?.revision]);
  const extensions = useMemo(() => cursor ? editorPosition(cursor) : [], [cursor]);
  useLayoutEffect(() => {
    if (!cursor) return;
    cursor.preview = preview;
    position.editor = cursor;
  }, [cursor, position, preview]);

  useProtectWorkspace("/files/explorer", () => saveTaskRef.current || contentRef.current !== savedContentRef.current ? {
    description: `${entry.name} 有未保存修改，继续操作会丢弃这些修改。`,
    preserveOnNavigate: true,
    // Wait for an explicit save already in progress; local files are not auto-saved.
    save: () => saveTaskRef.current ?? Promise.resolve(),
    discard: () => {
      contentRef.current = savedContentRef.current;
      setStatus("saved");
      setDiscardGeneration(value => value + 1);
    },
  } : null);

  const save = useCallback(async () => {
    const encoding = encodingRef.current;
    const revision = revisionRef.current;
    const content = contentRef.current;
    if (saveTaskRef.current) return saveTaskRef.current;
    if (!encoding || !revision || content === savedContentRef.current) return;
    const savingEntryRef = entry.entryRef;
    setStatus("saving");
    const task = (async () => {
      try {
        const response = await fileCommandData(commands.saveTextFile({
          entryRef: entry.entryRef,
          content,
          encoding,
          expectedRevision: revision,
        }));
        onSaved(savingEntryRef, response);
        showSaveSuccessToast(`已保存 ${entry.name}`);
        revisionRef.current = response.revision;
        if (cursor) cursor.revision = response.revision;
        savedContentRef.current = content;
        setStatus(contentRef.current === content ? "saved" : "dirty");
      } catch (error) {
        setStatus("error");
        toast.error(fileErrorMessage(error), { className: severeToastClassName });
      }
    })();
    saveTaskRef.current = task;
    try { await task; }
    finally { saveTaskRef.current = null; }
  }, [cursor, entry.entryRef, entry.name, onSaved]);

  const statusLabel = !opened ? (textQuery.isError ? "读取失败" : "读取中") : status === "dirty"
    ? "未保存"
    : status === "saving"
      ? "保存中"
      : status === "error"
        ? "保存失败"
        : "已保存";

  return (
    <div className="file-text-editor">
      <header className="file-preview-header file-text-editor__toolbar">
        <FileManagerIcon entry={entry} size={24} />
        <div className="file-preview-header__identity">
          <strong title={entry.name}>{entry.name}</strong>
          <span className="file-text-editor__badge" role="status" aria-live="polite"
            data-status={opened ? status : textQuery.isError ? "error" : "loading"}>{statusLabel}</span>
          <Glimpse openDelay={120} closeDelay={120}>
            <GlimpseTrigger asChild>
              <button className="icon-button" type="button" aria-label="文件信息"><Info size={15} /></button>
            </GlimpseTrigger>
            <GlimpseContent align="start" aria-label="文件属性">
              <dl className="file-text-editor__info">
                <dt>路径</dt><dd>{entry.displayPath}</dd>
                <dt>大小</dt><dd>{formatFileSize(entry.sizeBytes)}</dd>
                <dt>创建日期</dt><dd>{formatModifiedAt(entry.createdAt ?? null)}</dd>
                <dt>修改日期</dt><dd>{formatModifiedAt(entry.modifiedAt)}</dd>
              </dl>
            </GlimpseContent>
          </Glimpse>
        </div>
        <div className="file-text-editor__actions">
          {canPreview && <MarkupToggle preview={preview} toggle={() => setPreview(!preview)} />}
          <button className="icon-button" type="button" title="撤销（Ctrl+Z）" aria-label="撤销" disabled={preview || !editorReady || !historyState.canUndo} onClick={() => editorRef.current?.undo()}><Undo2 size={16} /></button>
          <button className="icon-button" type="button" title="重做（Ctrl+Y）" aria-label="重做" disabled={preview || !editorReady || !historyState.canRedo} onClick={() => editorRef.current?.redo()}><Redo2 size={16} /></button>
          <button
            className="icon-button"
            type="button"
            title={searchOpen ? "关闭搜索" : "搜索和替换（Ctrl+F）"}
            aria-label={searchOpen ? "关闭搜索" : "搜索和替换"}
            aria-expanded={searchOpen}
            disabled={preview || !editorReady}
            onClick={() => editorRef.current?.openSearch()}
          >
            {searchOpen ? <X size={16} /> : <Search size={16} />}
          </button>
          <button className="icon-button" type="button" title="保存（Ctrl+S）" aria-label="保存" disabled={!editorReady || (status !== "dirty" && status !== "error")} onClick={() => void save()}>
            {status === "saving" ? <LoaderCircle className="is-spinning" size={16} /> : <Save size={16} />}
          </button>
          {revealButton}
        </div>
      </header>
      <div className="file-text-editor__surface">
        {opened && (
          <div className="file-text-editor__codemirror" hidden={preview}>
            <TextCodeEditor
              extensions={extensions}
              appearance="document"
              preserveLineEndings
              showHistoryInMenu={false}
              ref={editorRef}
              key={`${entry.entryRef}:${opened.revision}:${discardGeneration}`}
              ariaLabel={`${entry.name} 文件编辑器`}
              fileName={entry.name}
              initialValue={discardGeneration > 0 ? savedContentRef.current : opened.content}
              onChange={(content) => {
                contentRef.current = content;
                if (!saveTaskRef.current) {
                  const dirty = content !== savedContentRef.current;
                  onHoldChange(dirty || interactive ? format : null);
                  setStatus(dirty ? "dirty" : "saved");
                }
              }}
              onSearchOpenChange={setSearchOpen}
              onReadyChange={setEditorReady}
              onHistoryChange={(canUndo, canRedo) => setHistoryState(previous => previous.canUndo === canUndo && previous.canRedo === canRedo ? previous : { canUndo, canRedo })}
              onSave={() => void save()}
            />
          </div>
        )}
        {visible && opened && preview && (csv
          ? <WorkbookPreview format="csv" content={contentRef.current} />
          : <FileMarkupPreview name={entry.name} content={contentRef.current} />)}
        {!opened && textQuery.isPending && (
          <div className="loading-state file-preview-placeholder" role="status">
            <LoaderCircle className="is-spinning" size={24} />
            <span>正在打开编辑器…</span>
          </div>
        )}
        {!opened && textQuery.isError && (
          <div className="empty-panel file-preview-placeholder file-preview-placeholder--error" role="alert">
            <strong>无法读取文本</strong>
            <span>{fileErrorMessage(textQuery.error)}</span>
            <button className="button button--secondary" type="button" disabled={textQuery.isFetching} onClick={() => void textQuery.refetch()}>重新读取</button>
          </div>
        )}
      </div>
    </div>
  );
}
