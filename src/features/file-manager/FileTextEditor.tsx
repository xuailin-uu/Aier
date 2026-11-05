import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { LoaderCircle, Redo2, Save, Search, Undo2 } from "lucide-react";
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
  const savingRef = useRef(false);
  const [status, setStatus] = useState<EditorStatus>("saved");
  const [editorReady, setEditorReady] = useState(false);
  const [historyState, setHistoryState] = useState({ canUndo: false, canRedo: false });
  activeEntryRef.current = entry.entryRef;

  useEffect(() => { setHistoryState({ canUndo: false, canRedo: false }); }, [entry.entryRef]);

  const textQuery = useQuery({
    queryKey: ["file-text-editor", entry.entryRef],
    queryFn: () => fileCommandData(commands.readTextFile({ entryRef: entry.entryRef })),
    retry: false,
    gcTime: 0,
  });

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
    if (!encoding || !revision || savingRef.current || content === savedContentRef.current) return;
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
      showSaveSuccessToast(`已保存 ${entry.name}`);
      if (activeEntryRef.current !== savingEntryRef) return;
      revisionRef.current = response.revision;
      savedContentRef.current = content;
      setStatus(contentRef.current === content ? "saved" : "dirty");
    } catch (error) {
      savingRef.current = false;
      if (activeEntryRef.current === savingEntryRef) setStatus("error");
      toast.error(fileErrorMessage(error), { className: severeToastClassName });
    }
  }, [entry.entryRef, entry.name, onSaved]);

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
          <button className="icon-button" type="button" title="撤销（Ctrl+Z）" aria-label="撤销" disabled={!editorReady || !historyState.canUndo} onClick={() => editorRef.current?.undo()}><Undo2 size={16} /></button>
          <button className="icon-button" type="button" title="重做（Ctrl+Y）" aria-label="重做" disabled={!editorReady || !historyState.canRedo} onClick={() => editorRef.current?.redo()}><Redo2 size={16} /></button>
          <button
            className="icon-button"
            type="button"
            title="搜索和替换（Ctrl+F）"
            aria-label="搜索和替换"
            disabled={!editorReady}
            onClick={() => editorRef.current?.openSearch()}
          >
            <Search size={16} />
          </button>
          <button className="icon-button" type="button" title="保存（Ctrl+S）" aria-label="保存" disabled={status !== "dirty" && status !== "error"} onClick={() => void save()}>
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
              key={`${entry.entryRef}:${textQuery.data.revision}`}
              ariaLabel={`${entry.name} 文件编辑器`}
              fileName={entry.name}
              initialValue={textQuery.data.content}
              onChange={(content) => {
                contentRef.current = content;
                if (!savingRef.current) {
                  setStatus(content === savedContentRef.current ? "saved" : "dirty");
                }
              }}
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
            <span>{fileErrorMessage(textQuery.error)}</span>
          </div>
        )}
      </div>
    </div>
  );
}
