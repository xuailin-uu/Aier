import { useQuery } from "@tanstack/react-query";
import { lazy, Suspense } from "react";
import { MessageResponse } from "../../components/ai-elements";
import { commands } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";

const SpreadsheetPreview = lazy(() => import("../cloud-documents").then((module) => ({ default: module.SpreadsheetPreview })));
const TextCodeEditor = lazy(() => import("../../components/editors").then((module) => ({ default: module.TextCodeEditor })));
const ignore = () => undefined;
const loading = <p className="ai-project-panel__message" role="status">正在加载文件预览…</p>;

export function ProjectFilePreview({ projectId, file, directory }: {
  projectId: string;
  file: { key: string; title: string; parts: string[] };
  directory: string;
}) {
  const preview = useQuery({
    queryKey: ["ai", "project-file", projectId, directory, file.key],
    queryFn: () => commandData(commands.readAiProjectFile({ projectId, relativePath: file.parts })),
    staleTime: 0,
    gcTime: 0,
    refetchOnWindowFocus: false,
    retry: false,
  });

  if (preview.isPending) return loading;
  if (preview.isError) return <div className="ai-project-panel__message">
    <p role="alert">{errorMessage(preview.error)}</p>
    <button type="button" className="button button--secondary" onClick={() => void preview.refetch()}>重试</button>
  </div>;

  const { kind, content } = preview.data;
  if (kind === "markdown") return <div className="ai-project-panel__markdown">
    <MessageResponse dompurifyConfig={{ FORBID_TAGS: ["img"] }}>{content}</MessageResponse>
  </div>;
  return <Suspense fallback={loading}>
    {kind === "spreadsheet"
      ? <SpreadsheetPreview name={file.title} content={content} />
      : <TextCodeEditor initialValue={content} ariaLabel={file.title} fileName={file.title} appearance="document" onChange={ignore} onSave={ignore} readOnly />}
  </Suspense>;
}
