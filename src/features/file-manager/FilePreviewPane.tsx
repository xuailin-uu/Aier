import { useEffect, useState, type ReactNode } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectItem,
} from "../../components/ui";
import type { PreviewSheet } from "./workbook-preview";
import { useQuery } from "@tanstack/react-query";
import { toast } from "sonner";
import { Clock3, CircleAlert, ExternalLink, FileQuestion, FolderOpen, HardDrive, LoaderCircle } from "lucide-react";

import type { DirectoryEntry, FilePreview, SaveTextFileResponse } from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { FileManagerIcon } from "./FileManagerIcon";
import { FileContentPreview } from "../../components/editors";
import { FileTextEditor } from "./FileTextEditor";
import { fileCommandData, fileErrorMessage } from "./ipc";
import { formatFileSize, formatModifiedAt } from "./model";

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
    void fileCommandData(commands.revealEntry({ entryRef: entry.entryRef })).catch((error) =>
      toast.error(fileErrorMessage(error)),
    );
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
            <span>支持代码、Office 文档、图片、PDF、音频和视频。</span>
          </div>
        </div>
      </section>
    );
  }

  const editing = !previewQuery.isError && (previewQuery.data?.kind === "text" || previewQuery.data?.kind === "webpage");
  const revealButton = (
    <button
      className="icon-button"
      type="button"
      title="在资源管理器中定位"
      aria-label="在资源管理器中定位"
      onClick={reveal}
    >
      <ExternalLink size={16} />
    </button>
  );

  return (
    <section className="file-preview-pane" aria-label={`${entry.name} 预览`}>
      {!editing && <header className="file-preview-header">
        <FileManagerIcon entry={entry} size={24} />
        <div className="file-preview-header__identity">
          <strong
            title={`${entry.displayPath}\n${formatFileSize(entry.sizeBytes)} · ${formatModifiedAt(entry.createdAt ?? null)}`}
          >
            {entry.name}
          </strong>
        </div>
        <dl className="file-preview-header__meta" aria-label="文件属性">
          <div title="文件大小">
            <dt>
              <HardDrive size={13} aria-hidden="true" />
              <span>大小</span>
            </dt>
            <dd>{formatFileSize(entry.sizeBytes)}</dd>
          </div>
          <div title="创建日期">
            <dt>
              <Clock3 size={13} aria-hidden="true" />
              <span>创建日期</span>
            </dt>
            <dd>{formatModifiedAt(entry.createdAt ?? null)}</dd>
          </div>
        </dl>
        {revealButton}
      </header>}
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
            <button
              className="button button--secondary"
              type="button"
              disabled={previewQuery.isFetching}
              onClick={() => void previewQuery.refetch()}
            >
              重试预览
            </button>
          </div>
        ) : (
          <PreviewBody revealButton={revealButton} preview={previewQuery.data} entry={entry} onEntrySaved={onEntrySaved} />
        )}
      </div>
    </section>
  );
}

function PreviewBody({
  revealButton,
  preview,
  entry,
  onEntrySaved,
}: {
  revealButton: ReactNode;
  preview: FilePreview;
  entry: DirectoryEntry;
  onEntrySaved: (entryRef: string, response: SaveTextFileResponse) => void;
}) {
  switch (preview.kind) {
    case "webpage":
    case "text":
      return <FileTextEditor key={entry.entryRef} entry={entry} onSaved={onEntrySaved} revealButton={revealButton} />;
    case "officeText":
      return (
        <article key={entry.entryRef} className="file-office-preview">
          <div className="file-office-caption">正文预览{preview.truncated && " · 仅显示部分内容"}</div>
          <div className="file-office-text">{preview.text}</div>
        </article>
      );
    case "spreadsheet":
      return <WorkbookPreview key={entry.entryRef} dataUrl={preview.dataUrl ?? ""} />;
    case "image":
    case "pdf":
    case "audio":
    case "video": {
      const media = preview.kind === "video" || preview.kind === "audio";
      const source = preview.dataUrl ?? (media ? convertFileSrc(entry.entryRef, "toolboxmedia") : "");
      return (
        <FileContentPreview
          key={entry.entryRef}
          kind={preview.kind}
          name={entry.name}
          dataUrl={source}
          className={"file-preview-" + (preview.kind === "audio" ? "media" : preview.kind)}
        />
      );
    }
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

function WorkbookPreview({ dataUrl }: { dataUrl: string }) {
  const [sheets, setSheets] = useState<PreviewSheet[] | null>();
  const [index, setIndex] = useState("0");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    setSheets(undefined);
    const worker = new Worker(new URL("./workbook.worker.ts", import.meta.url), { type: "module" });
    const finish = (value: PreviewSheet[] | null) => {
      window.clearTimeout(timer);
      worker.terminate();
      setSheets(value);
    };
    const timer = window.setTimeout(() => finish(null), 10000);
    worker.onmessage = (event: MessageEvent<PreviewSheet[] | null>) => finish(event.data);
    worker.onerror = () => finish(null);
    worker.postMessage(dataUrl.slice(dataUrl.indexOf(",") + 1));
    return () => {
      window.clearTimeout(timer);
      worker.terminate();
    };
  }, [dataUrl, attempt]);
  const sheet = sheets?.[Number(index)];
  if (sheets === undefined)
    return (
      <div className="file-preview-placeholder" role="status">
        正在读取工作表…
      </div>
    );
  if (!sheet || !sheets)
    return (
      <div className="file-preview-placeholder" role="alert">
        无法读取工作表，请检查文件格式或加密状态
        <button className="button button--secondary" onClick={() => setAttempt(attempt + 1)}>
          重试预览
        </button>
      </div>
    );
  return (
    <section className="file-office-preview">
      <div className="file-office-caption">
        <Select value={index} onValueChange={setIndex}>
          <SelectTrigger aria-label="切换工作表" size="sm">
            <SelectValue />
          </SelectTrigger>
          <SelectContent className="file-manager-scroll-surface">
            {sheets.map((item, i) => (
              <SelectItem key={i} value={String(i)}>
                {item.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {sheet.truncated && <span>仅显示部分内容</span>}
      </div>
      <div className="file-office-table" key={index}>
        <Table aria-label={sheet.name}>
          <TableHeader>
            <TableRow>
              <TableHead />
              {sheet.columns.map((column) => (
                <TableHead key={column}>{column}</TableHead>
              ))}
            </TableRow>
          </TableHeader>
          <TableBody>
            {sheet.rows.map((row, r) => (
              <TableRow key={r}>
                <TableHead scope="row">{r + 1}</TableHead>
                {row.map((cell, c) => (
                  <TableCell key={c} title={cell}>
                    {cell}
                  </TableCell>
                ))}
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
    </section>
  );
}
