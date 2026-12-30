import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { Dialog } from "radix-ui";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import Pagination from "antd/es/pagination";
import zhCN from "antd/es/locale/zh_CN";
import { commands, type KnowledgeDocumentTraceSummary } from "../../lib/ipc/bindings";
import { DocumentTraceDialog, traceDuration } from "./DocumentTraceDialog";
import { documentStatuses } from "./document-model";
import { commandData, knowledgeErrorMessage } from "./ipc";

const pageSize = 20;

export function KnowledgeTraceHistory({ onClose }: { onClose: () => void }) {
  const [page, setPage] = useState(1);
  const [detail, setDetail] = useState<KnowledgeDocumentTraceSummary | null>(null);
  const scroll = useRef<HTMLDivElement>(null);
  const previous = useRef<{ id: string; top: number } | null>(null);
  const query = useQuery({
    queryKey: ["knowledge", "trace-history", page, pageSize],
    queryFn: () => commandData(commands.listKnowledgeDocumentTraces({ page, pageSize })),
    gcTime: 0,
    refetchInterval: query => !detail && !query.state.error && query.state.data?.items.some(item =>
      item.status === "waiting" || item.status === "processing") ? 1500 : false,
  });
  const total = query.data?.total;
  const pages = Math.max(1, Math.ceil((total ?? 0) / pageSize));
  useEffect(() => {
    if (total !== undefined && page > pages) setPage(pages);
  }, [page, pages, total]);

  if (detail) return <DocumentTraceDialog baseId={detail.knowledgeBaseId} documentId={detail.documentId}
    documentName={detail.documentName} attemptId={detail.id} onClose={() => setDetail(null)} />;

  return <Dialog.Root open onOpenChange={open => { if (!open) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content workspace-dialog knowledge-trace-dialog knowledge-trace-history"
        onOpenAutoFocus={event => {
          if (!scroll.current || !previous.current) return;
          scroll.current.scrollTop = previous.current.top;
          const row = scroll.current.querySelector<HTMLButtonElement>(`[data-trace-id="${CSS.escape(previous.current.id)}"]`);
          previous.current = null;
          if (row) {
            event.preventDefault();
            row.focus({ preventScroll: true });
          }
        }}>
        <header>
          <div>
            <Dialog.Title>知识库 Trace</Dialog.Title>
            <Dialog.Description>所有知识库的文档处理记录，点击文档名查看各阶段耗时。</Dialog.Description>
          </div>
          <button type="button" className="icon-button" title="刷新记录" aria-label="刷新记录"
            disabled={query.isFetching} onClick={() => void query.refetch()}><RefreshCw size={15} aria-hidden="true" /></button>
          <DialogCloseButton title="关闭记录" aria-label="关闭记录" />
        </header>
        <div ref={scroll} className="knowledge-trace-scroll ui-list-scroll" key={page} aria-busy={query.isFetching}>
          {query.isPending ? <p role="status">正在读取 Trace…</p>
            : query.isError ? <p className="knowledge-error" role="alert">{knowledgeErrorMessage(query.error)}</p>
            : !total ? <p role="status">暂无文档处理记录</p>
            : <Table variant="list">
              <colgroup><col className="knowledge-trace-base" /><col /><col className="knowledge-trace-date" />
                <col className="knowledge-trace-count" /><col className="knowledge-trace-state" /><col className="knowledge-trace-time" /></colgroup>
              <TableHeader><TableRow>
                <TableHead>知识库</TableHead><TableHead>文档</TableHead><TableHead>开始时间</TableHead>
                <TableHead className="text-right">尝试</TableHead><TableHead>状态</TableHead><TableHead className="text-right">耗时</TableHead>
              </TableRow></TableHeader>
              <TableBody>{query.data.items.map(item => <TableRow key={item.id}>
                <TableCell title={item.knowledgeBaseName}>{item.knowledgeBaseName}</TableCell>
                <TableCell><button type="button" className="knowledge-document-name" title={item.documentName}
                  data-trace-id={item.id} onClick={() => {
                    previous.current = { id: item.id, top: scroll.current?.scrollTop ?? 0 };
                    setDetail(item);
                  }}><strong>{item.documentName}</strong></button></TableCell>
                <TableCell>{new Date(item.startedAt).toLocaleString("zh-CN", { hour12: false })}</TableCell>
                <TableCell className="text-right">{item.attempt}</TableCell>
                <TableCell><span className={`knowledge-document-status is-${item.status}`}>{documentStatuses[item.status]}</span></TableCell>
                <TableCell className="text-right">{traceDuration(item.durationMs)}</TableCell>
              </TableRow>)}</TableBody>
            </Table>}
        </div>
        <nav className="knowledge-pagination" aria-label="Trace 分页">
          <Pagination size="small" locale={zhCN.Pagination ?? {}} current={page} pageSize={pageSize}
            total={total ?? 0} showSizeChanger={false} showLessItems disabled={total === undefined}
            showTotal={count => total === undefined ? "—" : `共 ${count} 条`} onChange={setPage} />
        </nav>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
