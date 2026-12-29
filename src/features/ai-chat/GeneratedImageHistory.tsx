import type { CompanionLocations } from "./chat-view";
import { SearchField } from "../../components/ui/SearchField";
import { useSaveGeneratedImage } from "./save-generated-image";
import { useVirtualizer } from "@tanstack/react-virtual";
import DatePicker from "antd/es/date-picker";
import zhCN from "antd/es/date-picker/locale/zh_CN";
import dayjs from "dayjs";
import "dayjs/locale/zh-cn";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import AntImage from "antd/es/image";
import Skeleton from "antd/es/skeleton";
import {
  ChevronRight,
  Download,
  ImageOff,
  Images,
  LoaderCircle,
  MessageSquareText,
  RotateCcw,
  X,
} from "lucide-react";
import {
  useLayoutEffect,
  useMemo,
  useEffect,
  useRef,
  useState,
} from "react";


import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../components/ui";
import {
  commands,
  type AiChatConversation,
  type AiGeneratedImage,
  type AiGeneratedImagePage,
  type AiImageGenerationFormat,
  type AiImageGenerationQuality,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { observeElementNearViewport } from "./image-lazy-visibility";
import {
  defaultImageGenerationOptions,
  imageGenerationQualityOptions,
} from "./image-generation-options";

export const generatedImageHistoryQueryKey = ["ai", "chat", "generated-images"] as const;
export const generatedImagePageSize = 15;

const maxConcurrentThumbnailLoads = 3;
const maxQueuedThumbnailLoads = generatedImagePageSize + 3;
let activeThumbnailLoads = 0;

type ThumbnailTask = {
  signal: AbortSignal;
  started: boolean;
  run: () => Promise<string>;
  resolve: (value: string) => void;
  reject: (reason: unknown) => void;
  onAbort: () => void;
};

const thumbnailQueue: ThumbnailTask[] = [];

function drainThumbnailQueue() {
  while (activeThumbnailLoads < maxConcurrentThumbnailLoads && thumbnailQueue.length > 0) {
    const task = thumbnailQueue.shift();
    if (!task) return;
    task.signal.removeEventListener("abort", task.onAbort);
    if (task.signal.aborted) {
      task.reject(new Error("图片缩略图加载已取消"));
      continue;
    }
    task.started = true;
    activeThumbnailLoads += 1;
    void task.run()
      .then((value) => {
        if (task.signal.aborted) task.reject(new Error("图片缩略图加载已取消"));
        else task.resolve(value);
      })
      .catch(task.reject)
      .finally(() => {
        activeThumbnailLoads = Math.max(0, activeThumbnailLoads - 1);
        drainThumbnailQueue();
      });
  }
}

function scheduleThumbnailLoad(run: () => Promise<string>, signal: AbortSignal): Promise<string> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new Error("图片缩略图加载已取消"));
      return;
    }
    if (thumbnailQueue.length >= maxQueuedThumbnailLoads) {
      reject(new Error("等待加载的图片过多，请稍后重试"));
      return;
    }
    const task: ThumbnailTask = {
      signal,
      started: false,
      run,
      resolve,
      reject,
      onAbort: () => undefined,
    };
    task.onAbort = () => {
      if (task.started) return;
      const index = thumbnailQueue.indexOf(task);
      if (index >= 0) thumbnailQueue.splice(index, 1);
      reject(new Error("图片缩略图加载已取消"));
    };
    signal.addEventListener("abort", task.onAbort, { once: true });
    thumbnailQueue.push(task);
    drainThumbnailQueue();
  });
}

async function attachmentDataUrl(attachmentId: string): Promise<string> {
  const preview = await commandData(commands.readAiChatAttachment({ attachmentId }));
  if (!preview.dataBase64) throw new Error("图片内容为空");
  return `data:${preview.mediaType};base64,${preview.dataBase64}`;
}

async function thumbnailDataUrl(source: string): Promise<string> {
  const image = document.createElement("img");
  image.decoding = "async";
  try {
    await new Promise<void>((resolve, reject) => {
      let settled = false;
      let timeout = 0;
      const finish = (callback: () => void) => {
        if (settled) return;
        settled = true;
        window.clearTimeout(timeout);
        image.onload = null;
        image.onerror = null;
        callback();
      };
      timeout = window.setTimeout(
        () => finish(() => reject(new Error("生成图片缩略图超时"))),
        15_000,
      );
      image.onload = () => finish(resolve);
      image.onerror = () => finish(() => reject(new Error("图片内容无法解码")));
      image.src = source;
    });
    const maxDimension = 384;
    const scale = Math.min(1, maxDimension / image.naturalWidth, maxDimension / image.naturalHeight);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
    try {
      const context = canvas.getContext("2d");
      if (!context) throw new Error("无法生成图片缩略图");
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      const thumbnail = canvas.toDataURL("image/webp", 0.78);
      if (!thumbnail || thumbnail === "data:,") throw new Error("无法生成图片缩略图");
      return thumbnail;
    } finally {
      canvas.width = 0;
      canvas.height = 0;
    }
  } finally {
    image.onload = null;
    image.onerror = null;
    image.src = "";
  }
}

const imageSkeletonStyles = {
  root: { display: "block", width: "100%", height: "100%" },
  content: { width: "100%", height: "100%" },
} as const;

function GeneratedImagePreview({
  image,
  preview = false,
}: {
  image: AiGeneratedImage;
  preview?: boolean;
}) {
  const rootRef = useRef<HTMLDivElement>(null);
  const [visible, setVisible] = useState(false);
  const [thumbnailUrl, setThumbnailUrl] = useState("");
  const [originalUrl, setOriginalUrl] = useState("");
  const [previewVisible, setPreviewVisible] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [retryVersion, setRetryVersion] = useState(0);

  useEffect(() => {
    if (visible) return;
    const root = rootRef.current;
    if (!root) {
      setVisible(true);
      return;
    }
    return observeElementNearViewport(root, () => setVisible(true), { viewportSelector: ".ai-chat-creations__body" });
  }, [visible]);

  useEffect(() => {
    if (!visible) return;
    const controller = new AbortController();
    setLoading(true);
    setError(null);
    void scheduleThumbnailLoad(async () => {
      const source = await attachmentDataUrl(image.attachment.id);
      return thumbnailDataUrl(source);
    }, controller.signal)
      .then(setThumbnailUrl)
      .catch((reason) => {
        if (!controller.signal.aborted) setError(errorMessage(reason));
      })
      .finally(() => {
        if (!controller.signal.aborted) setLoading(false);
      });
    return () => controller.abort();
  }, [image.attachment.id, retryVersion, visible]);

  useEffect(() => {
    if (!previewVisible || originalUrl) return;
    const controller = new AbortController();
    void scheduleThumbnailLoad(
      () => attachmentDataUrl(image.attachment.id),
      controller.signal,
    )
      .then((source) => {
        if (!controller.signal.aborted) setOriginalUrl(source);
      })
      .catch((reason) => {
        if (!controller.signal.aborted) setError(errorMessage(reason));
      });
    return () => controller.abort();
  }, [image.attachment.id, originalUrl, previewVisible]);

  const content = loading && !thumbnailUrl ? (
    <div className="ai-chat-creation-image__skeleton" role="status">
      <Skeleton.Image active styles={imageSkeletonStyles} />
      <span className="sr-only">正在加载 {image.attachment.fileName}</span>
    </div>
  ) : thumbnailUrl ? (
    preview ? (
      <AntImage
        alt={image.prompt || image.attachment.fileName}
        preview={{
          src: originalUrl || thumbnailUrl,
          open: previewVisible,
          onOpenChange: (open) => {
            setPreviewVisible(open);
            if (!open) setOriginalUrl("");
          },
        }}
        src={thumbnailUrl}
      />
    ) : (
      <img alt="" draggable={false} src={thumbnailUrl} />
    )
  ) : (
    <div className="ai-chat-creation-image__error" title={error ?? "图片加载失败"}>
      <ImageOff aria-hidden="true" size={20} />
      {preview && (
        <button type="button" onClick={() => setRetryVersion((value) => value + 1)}>
          重新加载
        </button>
      )}
    </div>
  );

  return (
    <div
      aria-busy={loading}
      className="ai-chat-creation-image"
      ref={rootRef}
      title={error ?? image.attachment.fileName}
    >
      {content}
    </div>
  );
}

export function GeneratedImageSidebarSection({
  active,
  compact = false,
  onOpen,
  onOpenConversation,
}: {
  compact?: boolean;
  active: boolean;
  onOpen: () => void;
  onOpenConversation: (conversation: AiChatConversation) => void;
}) {
  const query = useQuery({
    queryKey: [...generatedImageHistoryQueryKey, "sidebar"],
    enabled: !compact,
    queryFn: () => commandData(commands.listAiGeneratedImages({
      page: 1,
      pageSize: 3,
      search: null,
      createdAtFrom: null,
      createdAtBefore: null,
      outputFormat: null,
      quality: null,
    })),
  });
  const images = query.data?.items ?? [];

  return (
    <section className="ai-chat-sidebar__creations" aria-label="我的创作">
      <button
        aria-current={active ? "page" : undefined}
        className="ai-chat-sidebar-action ai-chat-sidebar-action--creations"
        onClick={onOpen}
        type="button"
      >
        <Images aria-hidden="true" size={17} />
        <span>我的创作</span>
        {query.isFetching ? (
          <LoaderCircle aria-label="正在刷新创作预览" className="is-spinning" size={14} />
        ) : (
          <ChevronRight aria-hidden="true" size={15} />
        )}
      </button>
      {compact ? null : images.length > 0 ? (
        <div className="ai-chat-sidebar__creation-grid">
          {images.map((image) => (
            <button
              aria-label={`打开创作所在会话：${image.prompt || image.attachment.fileName}`}
              key={image.attachment.id}
              onClick={() => onOpenConversation(image.conversation)}
              type="button"
            >
              <GeneratedImagePreview image={image} />
            </button>
          ))}
        </div>
      ) : query.isPending ? (
        <div className="ai-chat-sidebar__creation-grid" aria-label="正在加载创作预览">
          {[0, 1, 2].map((value) => (
            <div className="ai-chat-sidebar__creation-placeholder" key={value} />
          ))}
        </div>
      ) : (
        <p className="ai-chat-sidebar__creation-empty">
          {query.isError ? "创作预览加载失败" : "还没有生图记录"}
        </p>
      )}
    </section>
  );
}

type FormatFilter = "all" | AiImageGenerationFormat;
type QualityFilter = "all" | AiImageGenerationQuality;

const formatLabels: Record<AiImageGenerationFormat, string> = {
  png: "PNG",
  jpeg: "JPEG",
  webp: "WebP",
};

const qualityLabels = new Map<AiImageGenerationQuality, string>(
  imageGenerationQualityOptions.map(({ id, label }) => [id, label]),
);
const recentCreationDayLimit = 7;
const millisecondsPerDay = 86_400_000;
const weekdayLabels = [
  "星期日",
  "星期一",
  "星期二",
  "星期三",
  "星期四",
  "星期五",
  "星期六",
] as const;

function localDateBoundary(value: string, nextDay = false): string | null {
  if (!value) return null;
  const date = new Date(`${value}T00:00:00`);
  if (nextDay) date.setDate(date.getDate() + 1);
  return date.toISOString();
}

function imageFormatLabel(mediaType: string): string {
  if (mediaType === "image/jpeg") return "JPEG";
  if (mediaType === "image/webp") return "WebP";
  return "PNG";
}

function localDayOrdinal(date: Date): number {
  return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / millisecondsPerDay;
}

export function creationDateLabel(value: string, now: Date = new Date()): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime()) || Number.isNaN(now.getTime())) return "";

  const dayDifference = localDayOrdinal(now) - localDayOrdinal(date);
  if (dayDifference === 0) {
    return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
  }
  if (dayDifference > 0 && dayDifference <= recentCreationDayLimit) {
    return weekdayLabels[date.getDay()] ?? `${date.getMonth() + 1}月${date.getDate()}日`;
  }
  return `${date.getMonth() + 1}月${date.getDate()}日`;
}

// Read the actual auto-fill grid so density, window and sidebar changes keep square cards aligned.
function useCreationRows(count: number) {
  const body = useRef<HTMLDivElement>(null);
  const [grid, setGrid] = useState<HTMLDivElement | null>(null);
  const [{ columns, stride }, setLayout] = useState({ columns: 1, stride: 0 });
  const rows = useVirtualizer({
    count: grid && stride ? Math.ceil(count / columns) : 0,
    getScrollElement: () => body.current,
    estimateSize: () => stride,
    overscan: 1,
  });
  useLayoutEffect(() => {
    if (!grid) return;
    const measure = () => {
      const style = getComputedStyle(grid);
      const tracks = style.gridTemplateColumns.split(" ");
      const gap = parseFloat(style.rowGap);
      if (!grid.clientWidth || !tracks.length) return;
      const size = (grid.clientWidth + gap) / tracks.length;
      setLayout(old => old.columns === tracks.length && old.stride === size
        ? old : { columns: tracks.length, stride: size });
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(grid);
    return () => observer.disconnect();
  }, [grid]);
  useLayoutEffect(() => { rows.measure(); }, [rows, stride, columns]);
  const visible = rows.getVirtualItems();
  const first = visible[0]?.index ?? 0;
  const end = (visible.at(-1)?.index ?? -1) + 1;
  return {
    body, setGrid, columns, stride, start: first * columns, end: end * columns,
    style: {
      paddingTop: first * stride,
      paddingBottom: Math.max(0, Math.ceil(count / columns) - end) * stride,
    },
  };
}

export function GeneratedImageHistory({
  onClose,
  onOpenConversation,
  positions,
}: {
  positions?: CompanionLocations;
  onClose: () => void;
  onOpenConversation: (conversation: AiChatConversation) => void;
}) {
  const saveImage = useSaveGeneratedImage();
  const [initial] = useState(() => positions?.creations);
  const [text, setText] = useState(initial?.text ?? "");
  const [search, setSearch] = useState(initial?.text.trim() ?? "");
  const [dateFrom, setDateFrom] = useState(initial?.dateFrom ?? "");
  const [dateTo, setDateTo] = useState(initial?.dateTo ?? "");
  const [format, setFormat] = useState<FormatFilter>(initial?.format ?? "all");
  const [quality, setQuality] = useState<QualityFilter>(initial?.quality ?? "all");
  const restoring = useRef(initial?.anchorId ? initial : null);
  useEffect(() => {
    const timer = window.setTimeout(() => setSearch(text.trim()), 250);
    return () => window.clearTimeout(timer);
  }, [text]);
  const query = useInfiniteQuery({
    queryKey: [...generatedImageHistoryQueryKey, "history", search, dateFrom, dateTo, format, quality],
    initialPageParam: 1,
    gcTime: 0,
    getNextPageParam: (page: AiGeneratedImagePage) => page.page < page.pageCount ? page.page + 1 : undefined,
    queryFn: ({ pageParam }) => commandData(commands.listAiGeneratedImages({
      page: pageParam,
      pageSize: generatedImagePageSize,
      search: search || null,
      createdAtFrom: localDateBoundary(dateFrom),
      createdAtBefore: localDateBoundary(dateTo, true),
      outputFormat: format === "all" ? null : format,
      quality: quality === "all" ? null : quality,
    })),
  });
  const images = useMemo(() => {
    const byId = new Map<string, AiGeneratedImage>();
    for (const page of query.data?.pages ?? []) {
      for (const image of page.items) byId.set(image.attachment.id, image);
    }
    return [...byId.values()];
  }, [query.data]);
  const { body, setGrid, columns, stride, start, end, style } = useCreationRows(images.length);
  const more = useRef<HTMLDivElement>(null);
  const { fetchNextPage, hasNextPage, isFetching, isError } = query;
  useLayoutEffect(() => {
    if (search !== initial?.text.trim() || dateFrom !== initial.dateFrom || dateTo !== initial.dateTo
      || format !== (initial.format ?? "all") || quality !== (initial.quality ?? "all")) {
      restoring.current = null;
      body.current?.scrollTo(0, 0);
    }
  }, [body, initial, search, dateFrom, dateTo, format, quality]);
  useLayoutEffect(() => {
    if (!positions) return;
    const node = body.current;
    if (!node) return;
    const capture = () => {
      if (restoring.current) return;
      const row = stride > 0 ? Math.floor(node.scrollTop / stride) : 0;
      positions.creations = { text, dateFrom, dateTo, format: format === "all" ? null : format,
        quality: quality === "all" ? null : quality, anchorId: images[row * columns]?.attachment.id ?? null,
        top: Math.max(0, node.scrollTop - row * stride) };
    };
    const cancel = () => { restoring.current = null; capture(); };
    capture();
    node.addEventListener("scroll", capture, { passive: true });
    node.addEventListener("pointerdown", cancel, { passive: true });
    node.addEventListener("wheel", cancel, { passive: true });
    return () => {
      node.removeEventListener("scroll", capture);
      node.removeEventListener("pointerdown", cancel);
      node.removeEventListener("wheel", cancel);
    };
  }, [positions, body, text, dateFrom, dateTo, format, quality, columns, stride, images]);
  useLayoutEffect(() => {
    const target = restoring.current;
    if (!target || !body.current || !stride || isFetching || isError) return;
    const index = images.findIndex(image => image.attachment.id === target.anchorId);
    if (index < 0 && hasNextPage) {
      void fetchNextPage({ cancelRefetch: false });
      return;
    }
    restoring.current = null;
    if (index >= 0) body.current.scrollTop = Math.floor(index / columns) * stride + (target.top ?? 0);
  }, [body, stride, columns, images, isFetching, isError, hasNextPage, fetchNextPage]);
  useEffect(() => {
    if (!more.current || !end || !hasNextPage || isFetching || isError) return;
    return observeElementNearViewport(more.current, () => {
      void fetchNextPage({ cancelRefetch: false });
    }, { viewportSelector: ".ai-chat-creations__body", preloadMargin: 96 });
  }, [end, images.length, hasNextPage, isFetching, isError, fetchNextPage]);
  const filtersActive = Boolean(text || dateFrom || dateTo || format !== "all" || quality !== "all");

  const resetFilters = () => {
    setText("");
    setSearch("");
    setDateFrom("");
    setDateTo("");
    setFormat("all");
    setQuality("all");
  };

  return (
    <section className="ai-chat-creations" aria-labelledby="ai-chat-creations-title">
      <header className="ai-chat-creations__header">
        <h1 id="ai-chat-creations-title">我的创作
          {query.data && <small>{query.data.pages[0]?.total} 张</small>}
        </h1>
        <div className="ai-chat-creations__filters" role="search" aria-label="生图历史筛选">
          <DatePicker.RangePicker
            className="ai-chat-creations__date"
            locale={zhCN}
            allowEmpty={[true, true]}
            placeholder={["开始日期", "结束日期"]}
            separator="至"
            value={[dateFrom ? dayjs(dateFrom) : null, dateTo ? dayjs(dateTo) : null]}
            onChange={(_, [from, to]) => {
              setDateFrom(from);
              setDateTo(to);
            }}
          />
          <Select value={format} onValueChange={value => setFormat(value as FormatFilter)}>
            <SelectTrigger aria-label="图片格式" className="ai-chat-creations__select" size="sm">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">全部格式</SelectItem>
              {Object.entries(formatLabels).map(([value, label]) => (
                <SelectItem key={value} value={value}>{label}</SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Select value={quality} onValueChange={value => setQuality(value as QualityFilter)}>
            <SelectTrigger aria-label="生成质量" className="ai-chat-creations__select" size="sm">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">全部质量</SelectItem>
              {imageGenerationQualityOptions.map(({ id, label }) => (
                <SelectItem key={id} value={id}>{label}</SelectItem>
              ))}
            </SelectContent>
          </Select>
          <SearchField
            type="search"
            placeholder="搜索提示词或会话"
            aria-label="搜索提示词或会话"
            value={text}
            onValueChange={setText}
          />
          {filtersActive && (
            <button className="icon-button" aria-label="清除筛选" title="清除筛选" onClick={resetFilters} type="button">
              <RotateCcw aria-hidden="true" size={15} />
            </button>
          )}
        </div>
        <button type="button" className="icon-button" aria-label="关闭我的创作" title="关闭" onClick={onClose}>
          <X size={16} />
        </button>
      </header>
      <div className="ai-chat-creations__body" ref={body}>
        {query.isPending ? (
          <div className="ai-chat-creations__state" role="status">
            <LoaderCircle aria-hidden="true" className="is-spinning" size={18} />
            正在加载创作…
          </div>
        ) : query.isError && !query.data ? (
          <div className="ai-chat-creations__state" role="alert">
            <ImageOff aria-hidden="true" size={24} />
            <span>{errorMessage(query.error)}</span>
            <button onClick={() => void query.refetch()} type="button">
              <RotateCcw aria-hidden="true" size={14} />
              重试
            </button>
          </div>
        ) : images.length === 0 ? (
          <div className="ai-chat-creations__state">
            <Images aria-hidden="true" size={28} />
            <strong>{filtersActive ? "没有符合筛选条件的图片" : "还没有创作"}</strong>
            <span>{filtersActive ? "调整关键词、日期、格式或质量后再试试。" : "在对话中使用 /生图 或模型的生图工具后，作品会显示在这里。"}</span>
          </div>
        ) : (
          <div className="ai-chat-creations__grid" ref={setGrid} style={style}>
            {images.slice(start, end).map((image) => (
              <ContextMenu key={image.attachment.id}>
                <ContextMenuTrigger asChild>
                  <article
                    aria-label={image.prompt || image.attachment.fileName}
                    className="ai-chat-creation-card"
                    tabIndex={0}
                  >
                    <GeneratedImagePreview image={image} preview />
                    <div className="ai-chat-creation-card__overlay">
                      <time dateTime={image.attachment.createdAt}>
                        {creationDateLabel(image.attachment.createdAt)}
                      </time>
                      <div className="ai-chat-creation-card__details">
                        <span>{imageFormatLabel(image.attachment.mediaType)}</span>
                        <span>
                          {qualityLabels.get(
                            image.quality ?? defaultImageGenerationOptions.quality,
                          )}
                        </span>
                      </div>
                    </div>
                  </article>
                </ContextMenuTrigger>
                <ContextMenuContent>
                  <ContextMenuItem disabled={saveImage.isPending} onSelect={() => saveImage.mutate(image.attachment.id)}>
                    <Download aria-hidden="true" size={14} />
                    下载
                  </ContextMenuItem>
                  <ContextMenuItem onSelect={() => onOpenConversation(image.conversation)}>
                    <MessageSquareText aria-hidden="true" size={14} />
                    查看对话
                  </ContextMenuItem>
                </ContextMenuContent>
              </ContextMenu>
            ))}
          </div>
        )}
        {hasNextPage && <div ref={more} aria-hidden="true" />}
        {query.isFetchingNextPage && <div role="status" className="ai-chat-creations__more">正在加载更多…</div>}
        {query.isError && query.data && <div className="ai-chat-creations__more" role="alert">
          {errorMessage(query.error)}
          <button type="button" className="button" onClick={() => void (
            query.isFetchNextPageError ? fetchNextPage() : query.refetch()
          )}>重试</button>
        </div>}
      </div>
    </section>
  );
}
