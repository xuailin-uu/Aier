import { useQuery } from "@tanstack/react-query";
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
import { FileTextEditor } from "./FileTextEditor";
import { fileCommandData, fileErrorMessage } from "./ipc";
import {
  formatFileSize,
  formatModifiedAt,
  sandboxedHtmlDocument,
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
    void fileCommandData(commands.revealEntry({ entryRef: entry.entryRef }));
  };

  if (!entry) {
    return (
      <section className="file-preview-pane file-preview-pane--empty" aria-label="文件预览">
        <header className="file-preview-header">
          <FileQuestion size={20} aria-hidden="true" />
          <strong>文件预览</strong>
        </header>
        <div className="file-preview-content">
          <div className="file-preview-placeholder">
            <FileQuestion size={30} aria-hidden="true" />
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
        <FileManagerIcon entry={entry} size={20} />
        <div className="file-preview-header__identity">
          <strong title={entry.name}>{entry.name}</strong>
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
        <button className="icon-button" type="button" aria-label="在资源管理器中定位" onClick={reveal}>
          <ExternalLink size={15} />
        </button>
      </header>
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
      return <FileTextEditor entry={entry} onSaved={onEntrySaved} />;
    case "webpage":
      return (
        <iframe
          className="file-preview-webpage"
          srcDoc={sandboxedHtmlDocument(preview.text ?? "")}
          sandbox=""
          referrerPolicy="no-referrer"
          title={`${entry.name} 网页预览`}
        />
      );
    case "image":
      return <img className="file-preview-image" src={preview.dataUrl ?? ""} alt={entry.name} />;
    case "pdf":
      return <iframe className="file-preview-pdf" src={preview.dataUrl ?? ""} title={`${entry.name} PDF 预览`} />;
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
