import { useRef, useState, type ReactNode } from "react";
import type { UseQueryResult } from "@tanstack/react-query";
import { Dialog, HoverCard } from "radix-ui";
import AntImage from "antd/es/image";
import { MoreHorizontal, RefreshCw } from "lucide-react";

import { FileContentPreview } from "../../components/editors/FileContentPreview";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { ElementButton as Button } from "../../components/ui";
import type { KnowledgeDocument, KnowledgeDocumentPreview } from "../../lib/ipc/bindings";
import { formatDocumentSize } from "./document-model";
import { knowledgeErrorMessage } from "./ipc";
import "./document-preview.css";

export function DocumentPreviewDrawer({ document, query, status, pending, onClose, onRetry, onCancel }: { document: KnowledgeDocument; query: UseQueryResult<KnowledgeDocumentPreview, Error>; status: ReactNode; pending: boolean; onClose: () => void; onRetry: () => void; onCancel: () => void }) {
  const heading = useRef<HTMLHeadingElement>(null);
  const previousFocus = useRef<HTMLElement | null>(null);
  const [drawer, setDrawer] = useState<HTMLDivElement | null>(null);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const busy = document.status === "waiting" || document.status === "processing";

  return <Dialog.Root open modal={false} onOpenChange={(open) => { if (!open) onClose(); }}>
    <div className="dialog-overlay knowledge-document-backdrop" aria-hidden="true" />
    <Dialog.Content ref={setDrawer} className="dialog-content knowledge-document-drawer"
      onOpenAutoFocus={(event) => {
        event.preventDefault();
        const current = globalThis.document.activeElement;
        previousFocus.current = current instanceof HTMLElement ? current : null;
        heading.current?.focus({ preventScroll: true });
      }}
      onCloseAutoFocus={(event) => {
        event.preventDefault();
        if (previousFocus.current?.isConnected) previousFocus.current.focus({ preventScroll: true });
      }}
      onInteractOutside={(event) => {
        if (event.target instanceof Element && event.target.closest("[data-knowledge-document-details]")) event.preventDefault();
        else if (!(event.target instanceof Element && event.target.matches(".knowledge-document-backdrop"))) previousFocus.current = null;
      }}
    >
      <header className="knowledge-document-preview-heading"><div><Dialog.Title ref={heading} tabIndex={-1} title={document.name}>{document.name}</Dialog.Title><Dialog.Description>文档预览</Dialog.Description></div><div className="knowledge-document-preview-controls">
        <HoverCard.Root open={detailsOpen} onOpenChange={setDetailsOpen} openDelay={120} closeDelay={120}><HoverCard.Trigger asChild><button type="button" className="icon-button" aria-label="更多文档详情" aria-expanded={detailsOpen}><MoreHorizontal size={18} aria-hidden="true" /></button></HoverCard.Trigger><HoverCard.Portal><HoverCard.Content data-knowledge-document-details className="knowledge-document-details-popover" side="bottom" align="end" sideOffset={8} collisionBoundary={drawer} collisionPadding={16}><h3>文档详情</h3><dl><dt>路径</dt><dd>{document.relativePath}</dd><dt>标签</dt><dd>{document.tags.join(" · ") || "暂无标签"}</dd><dt>解析引擎</dt><dd>{document.engine === "mineru" ? "MinerU" : "MarkItDown"}</dd><dt>分块数量</dt><dd>{document.chunkCount}</dd><dt>更新时间</dt><dd>{new Date(document.updatedAt).toLocaleString("zh-CN")}</dd></dl></HoverCard.Content></HoverCard.Portal></HoverCard.Root>
        <DialogCloseButton aria-label="关闭文档预览" />
      </div></header>
      <dl className="knowledge-document-primary-details"><div><dt>类型 / 大小</dt><dd>{document.name.split(".").at(-1)?.toUpperCase()} · {formatDocumentSize(document.size)}</dd></div><div><dt>处理状态</dt><dd>{status}</dd></div></dl>
      {document.errorMessage && <p role="alert" className="knowledge-error knowledge-document-preview-error">{document.errorMessage}</p>}
      {document.status !== "completed" && <div className="knowledge-document-preview-actions">
        {busy
          ? <Button className="settings-action" disabled={pending} onClick={onCancel}>取消处理</Button>
          : <Button className="settings-action settings-action--primary" disabled={pending} onClick={onRetry}><RefreshCw size={14} aria-hidden="true" />{document.status === "uploaded" ? "开始处理" : "重新处理"}</Button>}
      </div>}
      <section className="knowledge-document-preview-surface" aria-label="文档预览内容">
        {query.isPending ? <p role="status" className="knowledge-document-preview-message">正在加载预览…</p>
          : query.isError ? <p role="alert" className="knowledge-document-preview-message">{knowledgeErrorMessage(query.error)}</p>
          : query.data.format === "pdf" ? <FileContentPreview kind="pdf" name={document.name} dataUrl={query.data.content} />
          : query.data.format === "image" ? <div className="knowledge-document-preview-image"><AntImage className="knowledge-document-image-preview" src={query.data.content} alt={document.name} preview={false} /></div>
          : <pre className="knowledge-document-preview">{query.data.content || "暂无可预览内容"}</pre>}
      </section>
      {query.data?.truncated && <small className="knowledge-document-preview-limit">仅展示前 256 KiB 内容</small>}
    </Dialog.Content>
  </Dialog.Root>;
}
