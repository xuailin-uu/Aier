import { fileDrag } from "../../lib/chat-drag";
import { scopedFile } from "./chat-drop-files";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ExternalLink, FolderOpen, RotateCw } from "lucide-react";
import { lazy, Suspense, useState } from "react";
import { toast } from "sonner";

import { FileContentPreview, TextCodeEditor } from "../../components/editors";
import { commands, type FilePreview, type AiReplyPreview, type ReplyFileTarget } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { useFileSource } from "./use-file-source";
import type { FileDraftSlot } from "./use-file-draft";
import type { ReplyFileTab } from "./companion-panel-model";

const SpreadsheetPreview = lazy(() => import("../cloud-documents").then(module => ({ default: module.SpreadsheetPreview })));
const ignore = () => undefined;
const loading = <p className="ai-project-panel__message" role="status">正在加载文件预览…</p>;

export function previewContent(data: FilePreview, name: string, updatedAt: number) {
  if (data.kind === "webpage") {
    return <FileContentPreview kind="webpage" name={name} text={data.text ?? ""} />;
  }
  switch (data.kind) {
    case "text":
      return <TextCodeEditor appearance="document" fileName={name} ariaLabel={name}
        readOnly initialValue={data.text ?? ""} value={data.text ?? ""} onChange={ignore} onSave={ignore} />;
    case "officeText":
      return <article className="ai-reply-preview__office">{data.text}</article>;
    case "spreadsheet":
      return <Suspense fallback={loading}>
        <SpreadsheetPreview key={updatedAt} name={name} content={data.dataUrl?.split(",")[1] ?? ""} />
      </Suspense>;
    case "image":
    case "pdf":
    case "audio":
    case "video":
      return <FileContentPreview kind={data.kind} name={name} dataUrl={data.dataUrl ?? ""} />;
    default:
      return <p className="ai-project-panel__message">此格式暂不支持预览，可在资源管理器中打开。</p>;
  }
}

export default function ReplyFilePreview({ tab, slot }: { tab: ReplyFileTab; slot: FileDraftSlot }) {
  const { conversationId, path, title } = tab;
  const [refresh, setRefresh] = useState(0);
  const client = useQueryClient();
  const queryKey = ["ai", "reply-preview", conversationId, path];
  const preview = useQuery({
    queryKey,
    staleTime: Infinity,
    initialData: (): AiReplyPreview | undefined => {
      const draft = slot.get();
      return draft ? {
        revision: draft.revision,
        preview: { kind: "text", text: draft.original, mimeType: null, dataUrl: null, truncated: false },
      } : undefined;
    },
    refetchOnReconnect: false,
    queryFn: async () => {
      const result = await commandData(commands.openAiMessageFile(conversationId, path, "preview"));
      if (!result) throw new Error("无法读取文件预览");
      return result;
    },
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
  });
  const data = preview.data?.preview;
  const source = (data?.kind === "text" || data?.kind === "webpage") && /\.(html?|md|markdown|mdown|mkd)$/i.test(title);
  const editor = useFileSource(title, { kind: "reply", conversationId, path }, slot,
    source ? { content: data.text ?? "", revision: preview.data?.revision ?? null } : undefined,
    (content, revision) => client.setQueryData<AiReplyPreview>(queryKey, {
      revision, preview: { kind: "text", mimeType: data?.mimeType ?? null, truncated: false, dataUrl: null, text: content },
    }));
  const open = (target: Exclude<ReplyFileTarget, "preview">) => {
    void commandData(commands.openAiMessageFile(conversationId, path, target))
      .catch(error => toast.error(errorMessage(error)));
  };
  return <section className="ai-reply-preview" aria-label={title + " 文件预览"}>
    <header className="ai-project-panel__bar">
      <span title={path} {...fileDrag(title, () => scopedFile(title, { kind: "reply", conversationId, path }))}>{path}</span>
      {source && editor.actions}
      <button className="icon-button" type="button" disabled={preview.isFetching || editor.dirty}
        title="刷新预览" aria-label="刷新预览" onClick={() => void preview.refetch().then(() => setRefresh(key => key + 1))}><RotateCw size={15} /></button>
      <button className="icon-button" type="button" title="在默认应用中打开" aria-label="在默认应用中打开"
        onClick={() => open("defaultApp")}><ExternalLink size={15} /></button>
      <button className="icon-button" type="button" title="在资源管理器中打开" aria-label="在资源管理器中打开"
        onClick={() => open("fileExplorer")}><FolderOpen size={15} /></button>
    </header>
    {data?.truncated && <p className="ai-project-panel__message" role="status">受预览大小限制，仅显示部分内容。</p>}
    <div className="ai-reply-preview__body" key={refresh}>
      {preview.isPending ? loading : preview.isError ? (
        <div className="ai-project-panel__message">
          <p role="alert">{errorMessage(preview.error)}</p>
          <button type="button" className="button button--secondary" onClick={() => void preview.refetch()}>重试</button>
        </div>
      ) : source ? editor.body : previewContent(preview.data.preview, title, preview.dataUpdatedAt)}
    </div>
  </section>;
}
