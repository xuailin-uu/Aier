import { useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Collapsible } from "radix-ui";
import { CheckCircle2, ChevronDown, ExternalLink, LoaderCircle, TriangleAlert, X } from "lucide-react";
import type { CloudDocumentMeta, CloudUploadItem, CloudUploadProgress } from "../../lib/ipc/bindings";
import { CloudDocumentIcon, documentSize } from "./presentation";

export type UploadState = {
  progress: CloudUploadProgress;
  items: CloudUploadItem[];
  running: boolean;
  error: string | null;
};

/** Composes the existing Radix Collapsible and virtual-list pattern. */
export function CloudUploadPanel({ upload, busy, onClose, onCancel, cancelling, onOpen }: {
  upload: UploadState;
  busy: boolean;
  onClose: () => void;
  onCancel?: () => void;
  cancelling?: boolean;
  onOpen: (meta: CloudDocumentMeta) => void;
}) {
  const [expanded, setExpanded] = useState(true);
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: upload.items.length, getScrollElement: () => scroll.current, estimateSize: () => 72, overscan: 3, enabled: expanded });
  const { progress, running, error } = upload;
  const failed = Boolean(error || progress.failed);
  const title = running ? "正在上传" : failed ? "上传未全部完成" : "全部上传成功";
  const Icon = running ? LoaderCircle : failed ? TriangleAlert : CheckCircle2;
  return <Collapsible.Root className="cloud-upload-panel" open={expanded} onOpenChange={setExpanded} aria-label="上传任务">
    <header className="cloud-upload-panel__header">
      <Icon size={30} className={running ? "cloud-upload-panel__status-icon is-spinning" : "cloud-upload-panel__status-icon"} data-status={running ? "running" : failed ? "failed" : "success"} aria-hidden="true" />
      <strong role="status">{title}</strong>
      <Collapsible.Trigger asChild><button className="icon-button" aria-label={expanded ? "收起上传列表" : "展开上传列表"} title={expanded ? "收起" : "展开"}><ChevronDown size={20} className="cloud-upload-panel__chevron" data-expanded={expanded} /></button></Collapsible.Trigger>
      <button className="icon-button" onClick={onClose} aria-label="关闭上传面板" title={running ? "隐藏面板，上传继续" : "关闭"}><X size={20} /></button>
    </header>
    <Collapsible.Content>
      <div className="cloud-upload-panel__summary" aria-live="polite">
        已上传 {progress.uploaded} 个任务{running && ` / ${progress.total}`}，共 {documentSize(progress.uploadedBytes, 2)}
        {running && onCancel && <button type="button" className="button button--secondary"
          disabled={cancelling} onClick={onCancel}>{cancelling ? "正在取消" : "取消上传"}</button>}
        {progress.failed > 0 && <span>，{progress.failed} 项失败</span>}
      </div>
      {running && <progress className="cloud-upload-panel__progress" max={Math.max(progress.total, 1)} value={progress.completed} aria-label="上传完成进度" />}
      {error && <p className="cloud-upload-panel__error" role="alert">{error}</p>}
      <div className="cloud-upload-panel__list" ref={scroll} style={{ height: Math.min(upload.items.length * 72, 288) }}>
        <div style={{ height: virtual.getTotalSize(), position: "relative" }} role="list" aria-label="上传结果">
          {virtual.getVirtualItems().map(row => {
            const item = upload.items[row.index]!;
            return <div className="cloud-upload-panel__item" role="listitem" key={item.index} style={{ transform: `translateY(${row.start}px)` }}>
              <CloudDocumentIcon kind={item.document?.kind ?? "binary"} name={item.document?.name ?? item.name} />
              <div className="cloud-upload-panel__details">
                <span title={item.name}>{item.name}</span>
                {item.error ? <small className="cloud-upload-panel__failure" title={item.error.message}><TriangleAlert size={13} />{item.error.message}</small> : <small>{documentSize(item.bytes, 2)} / {documentSize(item.bytes, 2)}</small>}
              </div>
              <button className="icon-button" aria-label={`打开 ${item.name}`} title="打开" disabled={busy || !item.document} onClick={() => { if (item.document) onOpen(item.document); }}><ExternalLink size={18} /></button>
            </div>;
          })}
        </div>
      </div>
    </Collapsible.Content>
  </Collapsible.Root>;
}
