import { FileContentPreview } from "../../components/editors";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { lazy, Suspense, useEffect } from "react";
import { commands, type AiProjectFileContent } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import type { FileDraftPort } from "./use-file-draft";
import { useFileSource } from "./use-file-source";

const SpreadsheetPreview = lazy(() => import("../cloud-documents").then((module) => ({ default: module.SpreadsheetPreview })));
const loading = <p className="ai-project-panel__message" role="status">正在加载文件预览…</p>;

export function ProjectFilePreview({ projectId, file, directory, slot, onClose, onStatus, actionsTarget }: {
  actionsTarget?: HTMLDivElement | null;
  projectId: string;
  file: { key: string; title: string; parts: string[] };
  directory: string;
  slot: FileDraftPort;
  onClose?: () => void;
  onStatus?: (key: string, status: "loading" | "saved" | "error") => void;
}) {
  const client = useQueryClient();
  const queryKey = ["ai", "project-file", projectId, directory, file.key];
  const preview = useQuery({
    queryKey,
    queryFn: () => commandData(commands.readAiProjectFile({ projectId, relativePath: file.parts })),
    gcTime: 0, retry: false, refetchOnWindowFocus: false, refetchOnReconnect: false,
    staleTime: Infinity,
    initialData: (): AiProjectFileContent | undefined => {
      const draft = slot.get();
      return draft ? {
        kind: /\.(md|markdown|mdown|mkd)$/i.test(file.title) ? "markdown" : "text",
        content: draft.original, revision: draft.revision,
      } : undefined;
    },
  });
  useEffect(() => {
    onStatus?.(file.key, preview.isPending ? "loading" : preview.isError ? "error" : "saved");
  }, [file.key, preview.isPending, preview.isError, onStatus]);
  const data = preview.data;
  const editable = data?.kind === "text" || data?.kind === "markdown";
  const editor = useFileSource(file.title, { kind: "project", projectId, relativePath: file.parts }, slot,
    editable ? data : undefined,
    (content, revision) => client.setQueryData(queryKey, (): AiProjectFileContent => ({
      kind: data?.kind === "markdown" ? "markdown" : "text", content, revision,
    })), directory);
  return <>
    {actionsTarget && editable && createPortal(editor.actions, actionsTarget)}
    {actionsTarget === undefined && <header className="ai-project-panel__bar">
      {editable && editor.actions}
      {onClose && <button type="button" className="icon-button" aria-label="关闭文件预览" title="关闭文件预览"
        onClick={onClose}><X size={16} aria-hidden="true" /></button>}
    </header>}
    {preview.isPending ? loading : preview.isError ? (
      <div className="ai-project-panel__message">
        <p role="alert">{errorMessage(preview.error)}</p>
        <button type="button" className="button button--secondary" onClick={() => void preview.refetch()}>重试</button>
      </div>
    ) : data?.kind === "pdf" ? (
      <FileContentPreview kind="pdf" name={file.title} dataUrl={data.content} />
    ) : data?.kind === "spreadsheet" ? (
      <Suspense fallback={loading}><SpreadsheetPreview name={file.title} content={data.content} /></Suspense>
    ) : editor.body}
  </>;
}
