import { useRunEvidence } from "./TeamRunContext";
import { fileDrag } from "../../lib/chat-drag";
import { decodedFile } from "./chat-drop-files";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, ChevronRight, LoaderCircle, RotateCcw } from "lucide-react";
import { Accordion } from "radix-ui";
import { lazy, Suspense, useRef, useState, type UIEvent } from "react";

import { MessageAction } from "../../components/ai-elements";
import { type AgentDiffFile } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { previewContent } from "./ReplyFilePreview";
import { agentFileIcon } from "./agent-file-icons";

const DiffEditor = lazy(() => import("./AgentDiffEditor"));

export type AgentDiffReference = { conversationId: string; messageId: string; callId: string };

const fileActions = { created: "新增", modified: "修改", deleted: "删除" };

function FileComparison({ reference, file }: { reference: AgentDiffReference; file: AgentDiffFile }) {
  const evidence = useRunEvidence();
  const { conversationId, messageId, callId } = reference;
  const hasText = file.added !== null && file.removed !== null;
  const binary = !hasText && file.kind === "created";
  const preview = useQuery({
    queryKey: [evidence.key("ai-agent-diff-preview"), conversationId, messageId, callId, file.path],
    queryFn: context => evidence.read(context, () => evidence.preview(conversationId, messageId, callId, file.path)),
    enabled: binary, gcTime: 0, staleTime: Infinity, retry: false,
  });
  const comparison = useQuery({
    queryKey: [evidence.key("ai-agent-file-diff"), conversationId, messageId, callId, file.path],
    queryFn: context => evidence.read(context, () => evidence.text(conversationId, messageId, callId, file.path)),
    enabled: hasText,
    gcTime: 0,
    staleTime: Infinity,
    retry: false,
  });
  if (binary) {
    const data = preview.data;
    const name = file.path.split("/").at(-1) ?? file.path;
    return <div className="ai-chat-agent-diff__preview">
      {preview.isPending ? <p className="ai-chat-agent-diff__notice" role="status">正在加载文件预览…</p>
        : preview.isError ? <div className="ai-chat-agent-diff__notice" role="alert">
          <p>{errorMessage(preview.error)}</p>
          <button type="button" className="button button--quiet" onClick={() => void preview.refetch()}>重试</button>
        </div>
        : !data ? <p className="ai-chat-agent-diff__notice">这次变更没有保留可预览的文件内容。</p>
          : <>
            {data.truncated && <p role="status" className="ai-chat-agent-diff__notice">仅显示部分内容。</p>}
            {previewContent(data, name, preview.dataUpdatedAt)}
          </>}
    </div>;
  }
  const loading = <p className="ai-chat-agent-diff__notice" role="status">正在加载代码对比…</p>;
  return (
    <div className="ai-chat-agent-diff__editor">
      {!hasText || comparison.data === null ? (
        <p className="ai-chat-agent-diff__notice">二进制文件或未保存文本快照</p>
      ) : comparison.isError ? (
        <div className="ai-chat-agent-diff__notice" role="alert">
          <p>{errorMessage(comparison.error)}</p>
          <button type="button" className="button button--quiet" onClick={() => void comparison.refetch()}>重试</button>
        </div>
      ) : comparison.data ? (
        <Suspense fallback={loading}>
          <DiffEditor path={file.path} text={comparison.data} />
        </Suspense>
      ) : loading}
    </div>
  );
}

export default function AgentFileDiff(reference: AgentDiffReference) {
  const evidence = useRunEvidence();
  const { conversationId, messageId, callId } = reference;
  const viewport = useRef<HTMLDivElement>(null);
  const [expandedFile, setExpandedFile] = useState("");
  const pages = useInfiniteQuery({
    queryKey: [evidence.key("ai-agent-diff-files"), conversationId, messageId, callId],
    queryFn: context => evidence.read(context, () => evidence.files(conversationId, messageId, callId, context.pageParam)),
    initialPageParam: 0,
    getNextPageParam: (page) => page.nextOffset ?? undefined,
    gcTime: 0,
    staleTime: Infinity,
    retry: false,
  });
  const files = pages.data?.pages.flatMap((page) => page.items) ?? [];
  const virtual = files.length > 15;
  const rows = useVirtualizer({
    count: files.length,
    enabled: virtual,
    getScrollElement: () => viewport.current,
    getItemKey: (index) => files[index]?.path ?? index,
    estimateSize: (index) => files[index]?.path === expandedFile ? 304 : 32,
    overscan: 4,
  });

  const loadNextPage = () => {
    if (pages.hasNextPage && !pages.isFetchingNextPage) void pages.fetchNextPage({ cancelRefetch: false });
  };
  const loadOnScroll = (event: UIEvent<HTMLDivElement>) => {
    const list = event.currentTarget;
    if (!pages.isFetchNextPageError && list.scrollHeight - list.scrollTop - list.clientHeight <= 32) {
      loadNextPage();
    }
  };
  const renderFile = (file: AgentDiffFile, index: number, top?: number) => {
    const name = file.path.split("/").at(-1) ?? file.path;
    const { Icon, color } = agentFileIcon(name);
    const drag = file.kind === "created" ? fileDrag(name, async () =>
      decodedFile(name, await commandData(evidence.bytes(conversationId, messageId, callId, file.path))))
      : file.kind === "modified" && file.added !== null ? fileDrag(name, async () => {
        const diff = await commandData(evidence.text(conversationId, messageId, callId, file.path));
        if (!diff) throw new Error("文件快照已不可用");
        return new File([diff.after], name, { type: "text/plain" });
      }) : {};
    return (
      <Accordion.Item
        asChild
        key={file.path}
        value={file.path}
      >
        <li
          data-index={index}
          className="ai-chat-agent-diff__item"
          ref={top === undefined ? undefined : rows.measureElement}
          style={top === undefined ? undefined : { position: "absolute", insetInline: 0, top: 0, transform: `translateY(${top}px)` }}
        >
          <Accordion.Header asChild>
            <div>
              <Accordion.Trigger {...drag} className="ai-chat-agent-diff__file" title={file.path}>
                <Icon aria-hidden="true" className="ai-chat-agent-file-icon" size={14} color={color} style={{ color }} />
                <span className="ai-chat-agent-diff__path" dir="ltr">{file.path}</span>
                <span className="sr-only">{fileActions[file.kind]}</span>
                {file.added !== null && file.added > 0 && <span data-change="added" aria-label={`新增 ${file.added} 行`}>+{file.added}</span>}
                {file.removed !== null && file.removed > 0 && <span data-change="removed" aria-label={`删除 ${file.removed} 行`}>-{file.removed}</span>}
                <ChevronRight aria-hidden="true" size={14} className="ai-chat-agent-diff__chevron" />
              </Accordion.Trigger>
            </div>
          </Accordion.Header>
          <Accordion.Content>
            <FileComparison reference={reference} file={file} />
          </Accordion.Content>
        </li>
      </Accordion.Item>
    );
  };

  return (
    <section className="ai-chat-agent-diff" aria-label="代码差异">
      {pages.isPending ? <p className="ai-chat-agent-diff__notice" role="status">正在加载变更文件…</p>
        : !pages.data && pages.isError ? <div className="ai-chat-agent-diff__notice" role="alert">
          <p>{errorMessage(pages.error)}</p>
          <button type="button" className="button button--quiet" onClick={() => void pages.refetch()}>重试</button>
        </div> : files.length === 0 ? <p className="ai-chat-agent-diff__notice">没有文件变更</p>
          : <div className="ai-chat-agent-diff__scroll" ref={viewport} onScroll={loadOnScroll}>
            <Accordion.Root asChild type="single" collapsible value={expandedFile} onValueChange={setExpandedFile}>
              <ol aria-label="变更文件" className="ai-chat-agent-diff__files"
                style={virtual ? { position: "relative", height: rows.getTotalSize() } : undefined}>
                {virtual ? rows.getVirtualItems().map(({ index, start }) => {
                  const file = files[index];
                  return file ? renderFile(file, index, start) : null;
                }) : files.map((file, index) => renderFile(file, index))}
              </ol>
            </Accordion.Root>
          </div>}
      {pages.isFetchNextPageError && <p className="ai-chat-agent-diff__notice" role="alert">{errorMessage(pages.error)}</p>}
      {pages.hasNextPage && (
        <MessageAction className="ai-chat-agent-diff__more"
          tooltip={pages.isFetchingNextPage ? "正在加载变更文件…" : pages.isFetchNextPageError ? "重试加载" : "再加载 5 个文件"}
          disabled={pages.isFetchingNextPage} onClick={loadNextPage}>
          {pages.isFetchingNextPage ? <LoaderCircle aria-hidden="true" className="is-spinning" size={16} />
            : pages.isFetchNextPageError ? <RotateCcw aria-hidden="true" size={16} /> : <ChevronDown aria-hidden="true" size={16} />}
        </MessageAction>
      )}
    </section>
  );
}
