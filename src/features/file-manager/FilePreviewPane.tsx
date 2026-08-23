import { useQuery } from "@tanstack/react-query";
import {
  CircleAlert,
  ExternalLink,
  FileQuestion,
  FolderOpen,
  LoaderCircle,
} from "lucide-react";

import type { DirectoryEntry, FilePreview } from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { FileManagerIcon } from "./FileManagerIcon";
import { fileCommandData, fileErrorMessage } from "./ipc";
import { formatFileSize, formatModifiedAt } from "./model";

export function FilePreviewPane({ entry }: { entry: DirectoryEntry | null }) {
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
    void fileCommandData(commands.revealEntry({ entryRef: entry.entryRef }));
  };

  if (!entry) {
    return (
      <section className="file-preview-pane file-preview-pane--empty" aria-label="文件预览">
        <FileQuestion size={30} aria-hidden="true" />
        <strong>选择文件以预览</strong>
        <span>支持文本、代码、图片、PDF、音频和常见视频格式。</span>
      </section>
    );
  }

  return (
    <section className="file-preview-pane" aria-label={`${entry.name} 预览`}>
      <header className="file-preview-header">
        <FileManagerIcon entry={entry} size={24} />
        <div>
          <strong title={entry.name}>{entry.name}</strong>
          <span title={entry.displayPath}>{entry.displayPath}</span>
        </div>
        <button className="icon-button" type="button" aria-label="在资源管理器中定位" onClick={reveal}>
          <ExternalLink size={15} />
        </button>
      </header>
      <dl className="file-preview-meta">
        <div><dt>类型</dt><dd>{entry.isDirectory ? "文件夹" : "文件"}</dd></div>
        <div><dt>大小</dt><dd>{formatFileSize(entry.sizeBytes)}</dd></div>
        <div><dt>修改时间</dt><dd>{formatModifiedAt(entry.modifiedAt)}</dd></div>
      </dl>
      <div className="file-preview-content">
        {entry.isDirectory ? (
          <div className="file-preview-placeholder">
            <FolderOpen size={30} aria-hidden="true" />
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
            <span>{fileErrorMessage(previewQuery.error)}</span>
          </div>
        ) : (
          <PreviewBody preview={previewQuery.data} name={entry.name} />
        )}
      </div>
    </section>
  );
}

function PreviewBody({
  preview,
  name,
}: {
  preview: FilePreview;
  name: string;
}) {
  switch (preview.kind) {
    case "text":
      return (
        <div className="file-preview-text-wrap">
          {preview.truncated && <span className="file-preview-notice">仅显示前 1MB 内容</span>}
          <pre className="file-preview-text">{preview.text}</pre>
        </div>
      );
    case "image":
      return <img className="file-preview-image" src={preview.dataUrl ?? ""} alt={name} />;
    case "pdf":
      return <iframe className="file-preview-pdf" src={preview.dataUrl ?? ""} title={`${name} PDF 预览`} />;
    case "audio":
      return <audio className="file-preview-media" src={preview.dataUrl ?? ""} controls preload="metadata" />;
    case "video":
      return <video className="file-preview-video" src={preview.dataUrl ?? ""} controls preload="metadata" />;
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
