import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { LoaderCircle, Redo2, Save, Search, Undo2, X } from "lucide-react";
import { toast } from "sonner";

import {
  TextCodeEditor,
  type TextCodeEditorHandle,
} from "../../components/editors";
import {
  severeToastClassName,
  showSaveSuccessToast,
} from "../../components/ui";
import type {
  DirectoryEntry,
  SaveTextFileResponse,
  TextFileEncoding,
} from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { fileCommandData, fileErrorMessage } from "./ipc";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";

type EditorStatus = "saved" | "dirty" | "saving" | "error";

type FileTextEditorProps = {
  entry: DirectoryEntry;
  onSaved: (entryRef: string, response: SaveTextFileResponse) => void;
};

export function FileTextEditor({ entry, onSaved }: FileTextEditorProps) {
  const editorRef = useRef<TextCodeEditorHandle>(null);
  const contentRef = useRef("");
  const savedContentRef = useRef("");
  const encodingRef = useRef<TextFileEncoding | null>(null);
  const revisionRef = useRef<string | null>(null);
  const activeEntryRef = useRef(entry.entryRef);
  const saveTaskRef = useRef<Promise<void> | null>(null);
  const [discardGeneration, setDiscardGeneration] = useState(0);
  const [status, setStatus] = useState<EditorStatus>("saved");
  const [searchOpen, setSearchOpen] = useState(false);
  const [editorReady, setEditorReady] = useState(false);
  const [historyState, setHistoryState] = useState({ canUndo: false, canRedo: false });
  activeEntryRef.current = entry.entryRef;

  useEffect(() => { setHistoryState({ canUndo: false, canRedo: false }); }, [entry.entryRef]);

  const textQuery = useQuery({
    queryKey: ["file-text-editor", entry.entryRef],
    queryFn: () => fileCommandData(commands.readTextFile({ entryRef: entry.entryRef })),
    retry: false,
    gcTime: 0,
    staleTime: Infinity,
    // A focus/reconnect refetch must never replace a manually edited buffer.
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });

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

  useEffect(() => {
    const data = textQuery.data;
    if (!data) return;
    contentRef.current = data.content;
    savedContentRef.current = data.content;
    encodingRef.current = data.encoding;
    revisionRef.current = data.revision;
    setStatus("saved");
  }, [textQuery.data]);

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
        if (activeEntryRef.current !== savingEntryRef) return;
        revisionRef.current = response.revision;
        savedContentRef.current = content;
        setStatus(contentRef.current === content ? "saved" : "dirty");
      } catch (error) {
        if (activeEntryRef.current === savingEntryRef) setStatus("error");
        toast.error(fileErrorMessage(error), { className: severeToastClassName });
      }
    })();
    saveTaskRef.current = task;
    try { await task; }
    finally { saveTaskRef.current = null; }
  }, [entry.entryRef, entry.name, onSaved]);

  const statusLabel = !textQuery.data ? (textQuery.isError ? "读取失败" : "正在读取…") : status === "dirty"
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
          <button className="icon-button" type="button" title="撤销（Ctrl+Z）" aria-label="撤销" disabled={!editorReady || !historyState.canUndo} onClick={() => editorRef.current?.undo()}><Undo2 size={16} /></button>
          <button className="icon-button" type="button" title="重做（Ctrl+Y）" aria-label="重做" disabled={!editorReady || !historyState.canRedo} onClick={() => editorRef.current?.redo()}><Redo2 size={16} /></button>
          <button
            className="icon-button"
            type="button"
            title={searchOpen ? "关闭搜索" : "搜索和替换（Ctrl+F）"}
            aria-label={searchOpen ? "关闭搜索" : "搜索和替换"}
            aria-expanded={searchOpen}
            disabled={!editorReady}
            onClick={() => editorRef.current?.openSearch()}
          >
            {searchOpen ? <X size={16} /> : <Search size={16} />}
          </button>
          <button className="icon-button" type="button" title="保存（Ctrl+S）" aria-label="保存" disabled={!editorReady || (status !== "dirty" && status !== "error")} onClick={() => void save()}>
            {status === "saving" ? <LoaderCircle className="is-spinning" size={16} /> : <Save size={16} />}
          </button>
        </div>
      </div>
      <div className="file-text-editor__surface">
        {textQuery.data && (
          <div className="file-text-editor__codemirror">
            <TextCodeEditor
              appearance="document"
              preserveLineEndings
              showHistoryInMenu={false}
              ref={editorRef}
              key={`${entry.entryRef}:${textQuery.data.revision}:${discardGeneration}`}
              ariaLabel={`${entry.name} 文件编辑器`}
              fileName={entry.name}
              initialValue={discardGeneration > 0 ? savedContentRef.current : textQuery.data.content}
              onChange={(content) => {
                contentRef.current = content;
                if (!saveTaskRef.current) {
                  setStatus(content === savedContentRef.current ? "saved" : "dirty");
                }
              }}
              onSearchOpenChange={setSearchOpen}
              onReadyChange={setEditorReady}
              onHistoryChange={(canUndo, canRedo) => setHistoryState(previous => previous.canUndo === canUndo && previous.canRedo === canRedo ? previous : { canUndo, canRedo })}
              onSave={() => void save()}
            />
          </div>
        )}
        {textQuery.isPending && (
          <div className="file-preview-placeholder" role="status">
            <LoaderCircle className="is-spinning" size={24} />
            <span>正在打开编辑器…</span>
          </div>
        )}
        {textQuery.isError && (
          <div className="file-preview-placeholder file-preview-placeholder--error" role="alert">
            <strong>无法读取文本</strong>
            <span>{fileErrorMessage(textQuery.error)}</span>
            <button className="button button--secondary" type="button" disabled={textQuery.isFetching} onClick={() => void textQuery.refetch()}>重新读取</button>
          </div>
        )}
      </div>
    </div>
  );
}
