import { useQuery } from "@tanstack/react-query";
import { toast } from "sonner";
import {
  Clock3,
  CircleAlert,
  ExternalLink,
  FileQuestion,
  FolderOpen,
  HardDrive,
  LoaderCircle,
} from "lucide-react";

import type {
  DirectoryEntry,
  FilePreview,
  SaveTextFileResponse,
} from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { FileManagerIcon } from "./FileManagerIcon";
import { FileContentPreview } from "../../components/editors";
import { FileTextEditor } from "./FileTextEditor";
import { fileCommandData, fileErrorMessage } from "./ipc";
import {
  formatFileSize,
  formatModifiedAt,
} from "./model";

export function FilePreviewPane({
  entry,
  onEntrySaved,
}: {
  entry: DirectoryEntry | null;
  onEntrySaved: (entryRef: string, response: SaveTextFileResponse) => void;
}) {
  const previewQuery = useQuery({
    queryKey: ["file-preview", entry?.entryRef],
    queryFn: () => fileCommandData(commands.readFilePreview({ entryRef: entry!.entryRef })),
    enabled: Boolean(entry && !entry.isDirectory),
    retry: false,
    staleTime: 30_000,
    // Binary previews may reach 24MB, so retain only the currently observed preview.
    gcTime: 0,
  });

  const reveal = () => {
    if (!entry) return;
    void fileCommandData(commands.revealEntry({ entryRef: entry.entryRef }))
      .catch(error => toast.error(fileErrorMessage(error)));
  };

  if (!entry) {
    return (
      <section className="file-preview-pane file-preview-pane--empty" aria-label="文件预览">
        <header className="file-preview-header">
          <FileQuestion size={24} aria-hidden="true" />
          <strong>文件预览</strong>
        </header>
        <div className="file-preview-content">
          <div className="file-preview-placeholder">
            <FileQuestion size={24} aria-hidden="true" />
            <strong>选择文件以预览</strong>
            <span>支持代码高亮、网页、图片、PDF、音频和常见视频格式。</span>
          </div>
        </div>
      </section>
    );
  }

  return (
    <section className="file-preview-pane" aria-label={`${entry.name} 预览`}>
      <header className="file-preview-header">
        <FileManagerIcon entry={entry} size={24} />
        <div className="file-preview-header__identity">
          <strong title={`${entry.displayPath}\n${formatFileSize(entry.sizeBytes)} · ${formatModifiedAt(entry.modifiedAt)}`}>{entry.name}</strong>
        </div>
        <dl className="file-preview-header__meta" aria-label="文件属性">
          <div title="文件大小">
            <dt><HardDrive size={13} aria-hidden="true" /><span>大小</span></dt>
            <dd>{formatFileSize(entry.sizeBytes)}</dd>
          </div>
          <div title="修改时间">
            <dt><Clock3 size={13} aria-hidden="true" /><span>修改时间</span></dt>
            <dd>{formatModifiedAt(entry.modifiedAt)}</dd>
          </div>
        </dl>
        <button className="icon-button" type="button" title="在资源管理器中定位" aria-label="在资源管理器中定位" onClick={reveal}>
          <ExternalLink size={16} />
        </button>
      </header>
      <div className="file-preview-content">
        {entry.isDirectory ? (
          <div className="file-preview-placeholder">
            <FolderOpen size={24} aria-hidden="true" />
            <span>文件夹已就绪，可在左侧继续浏览。</span>
          </div>
        ) : previewQuery.isPending ? (
          <div className="file-preview-placeholder" role="status">
            <LoaderCircle className="is-spinning" size={24} aria-hidden="true" />
            <span>正在加载预览…</span>
          </div>
        ) : previewQuery.isError ? (
          <div className="file-preview-placeholder file-preview-placeholder--error" role="alert">
            <CircleAlert size={24} aria-hidden="true" />
            <strong>无法加载预览</strong>
            <span>{fileErrorMessage(previewQuery.error)}</span>
            <button className="button button--secondary" type="button" disabled={previewQuery.isFetching} onClick={() => void previewQuery.refetch()}>重试预览</button>
          </div>
        ) : (
          <PreviewBody preview={previewQuery.data} entry={entry} onEntrySaved={onEntrySaved} />
        )}
      </div>
    </section>
  );
}

function PreviewBody({
  preview,
  entry,
  onEntrySaved,
}: {
  preview: FilePreview;
  entry: DirectoryEntry;
  onEntrySaved: (entryRef: string, response: SaveTextFileResponse) => void;
}) {
  switch (preview.kind) {
    case "text":
      return <FileTextEditor key={entry.entryRef} entry={entry} onSaved={onEntrySaved} />;
    case "webpage": case "image": case "pdf": case "audio": case "video":
      return <FileContentPreview kind={preview.kind} name={entry.name} text={preview.text ?? ""} dataUrl={preview.dataUrl ?? ""} className={`file-preview-${preview.kind === "audio" ? "media" : preview.kind}`} />;
    case "directory":
    case "unsupported":
      return (
        <div className="file-preview-placeholder">
          <FileQuestion size={28} aria-hidden="true" />
          <span>此格式暂不支持内置预览，可使用右上角按钮在资源管理器中定位。</span>
        </div>
      );
  }
}
