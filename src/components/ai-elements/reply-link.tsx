import { useQuery } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { ExternalLink, Globe2, LoaderCircle } from "lucide-react";
import { createContext, useContext, useLayoutEffect, useRef, useState, type ReactElement } from "react";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { commands } from "../../lib/ipc/bindings";
import { replyLinkUrl } from "../../lib/reply-link";
import { measurePreview, previewGap } from "./reply-link-placement";
import {
  Glimpse, GlimpseContent, GlimpseDescription, GlimpseImage, GlimpseTitle, GlimpseTrigger,
} from "../ui/Glimpse";

export type LinkSource = { index?: number; url: string; title: string; snippet: string };
export const ReplySources = createContext<readonly LinkSource[] | null>(null);

const previewKey = ["ai", "link-preview"] as const;

export async function readLinkPreview(href: string, signal: AbortSignal) {
  signal.throwIfAborted();
  const id = crypto.randomUUID();
  const cancel = () => { void commands.cancelAiMessageLinkPreview(id).catch(() => undefined); };
  signal.addEventListener("abort", cancel, { once: true });
  try {
    const result = await commands.previewAiMessageLink(href, id);
    signal.throwIfAborted();
    if (result.status === "error") throw result.error;
    return result.data;
  } finally {
    signal.removeEventListener("abort", cancel);
  }
}

// The portal mounts only after the hover delay. Do not subscribe or prefetch for
// the other links in a long response. Keep just a few recent covers in memory.
function LinkDetails({ url, label, source, onOpen }: {
  url: URL;
  label: string;
  source: LinkSource | undefined;
  onOpen: () => void;
}) {
  const [failedCover, setFailedCover] = useState(false);
  const [failedIcon, setFailedIcon] = useState(false);
  const href = url.href.split("#", 1)[0]!;
  const preview = useQuery({
    queryKey: [...previewKey, href],
    queryFn: async ({ client, signal }) => {
      const cache = client.getQueryCache();
      const inactive = cache.findAll({ queryKey: previewKey, type: "inactive", fetchStatus: "idle" })
        .sort((a, b) => b.state.dataUpdatedAt - a.state.dataUpdatedAt);
      for (const old of inactive.slice(4)) cache.remove(old);
      const data = await readLinkPreview(href, signal);
      if (data.iconDataUrl) {
        client.setQueryData(["ai", "source-icon", url.origin], data.iconDataUrl);
      }
      return data;
    },
    enabled: isTauri(),
    retry: false,
    staleTime: 60_000,
    gcTime: 60_000,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  const data = preview.data;
  const title = data?.title || source?.title.trim() || (label && !replyLinkUrl(label) ? label : url.host);
  const description = data?.description || source?.snippet.trim() || url.origin + url.pathname;
  return <>
    <div className="glimpse__bar">
      {data?.iconDataUrl && !failedIcon
        ? <img src={data.iconDataUrl} alt="" width={18} height={18} onError={() => setFailedIcon(true)} />
        : <Globe2 size={17} aria-hidden="true" />}
      <bdi>{url.host}</bdi>
      {preview.isFetching && <LoaderCircle className="is-spinning" aria-label="正在读取网页预览" size={14} />}
      <button type="button" className="glimpse__open" onClick={onOpen}>
        打开<ExternalLink size={16} aria-hidden="true" />
      </button>
    </div>
    <div className="glimpse__body" aria-busy={preview.isFetching}>
      {data?.imageDataUrl && !failedCover && (
        <GlimpseImage src={data.imageDataUrl} alt="" decoding="async" onError={() => setFailedCover(true)} />
      )}
      <div className="glimpse__text">
        <GlimpseTitle dir="auto">{stripUserSkillPrefix(title)}</GlimpseTitle>
        <GlimpseDescription dir="auto">{stripUserSkillPrefix(description)}</GlimpseDescription>
      </div>
    </div>
  </>;
}

export function ReplyLink({ children, href, label, source }: {
  children: ReactElement;
  href: string;
  label?: string | undefined;
  source?: LinkSource;
}) {
  const results = useContext(ReplySources);
  const anchor = useRef<HTMLAnchorElement>(null);
  const dismissed = useRef(false);
  const dismiss = () => {
    dismissed.current = true;
    setPreview(null);
  };
  const [preview, setPreview] = useState<{
    text: string;
    boundary: Element | null;
    placement: ReturnType<typeof measurePreview>;
  } | null>(null);
  const open = preview !== null;
  const boundary = preview?.boundary;
  useLayoutEffect(() => {
    const link = anchor.current;
    if (!open || !link) return;
    const update = () => {
      const placement = measurePreview(link, boundary ?? null);
      setPreview(current => {
        if (!current) return null;
        const { side, padding, compact } = current.placement;
        const { top, bottom, left, right } = placement.padding;
        return side === placement.side && compact === placement.compact
          && padding.top === top && padding.bottom === bottom
          && padding.left === left && padding.right === right ? current : { ...current, placement };
      });
    };
    const observer = new ResizeObserver(update);
    if (boundary) observer.observe(boundary);
    observer.observe(document.documentElement);
    boundary?.addEventListener("scroll", update, true);
    return () => {
      observer.disconnect();
      boundary?.removeEventListener("scroll", update, true);
    };
  }, [boundary, open]);
  const normalized = replyLinkUrl(href);
  if (!normalized || (!source && !results)) return children;
  const changeOpen = (next: boolean) => {
    // Ignore delayed opens after a click or when a context menu restores focus.
    if (!next) return setPreview(null);
    const link = anchor.current;
    if (dismissed.current || !link?.matches(":hover, :focus-visible")) return;
    const area = link.closest("[data-reply-preview-boundary], [data-reply-menu-boundary]");
    setPreview({ text: link.textContent?.trim() ?? "", boundary: area, placement: measurePreview(link, area) });
  };
  const match = source ?? (open ? results?.find(item => replyLinkUrl(item.url) === normalized) : undefined);
  return <Glimpse open={open} onOpenChange={changeOpen} openDelay={300} closeDelay={180}>
    <GlimpseTrigger asChild ref={anchor} onClick={dismiss} onContextMenu={dismiss}
      onPointerMove={() => { dismissed.current = false; }}
      onFocus={event => {
        if (event.relatedTarget instanceof Element && !event.relatedTarget.closest('[role="menu"]')) {
          dismissed.current = false;
        }
      }}>
      {children}
    </GlimpseTrigger>
    <GlimpseContent className="glimpse--link" data-ai-reply-link-preview aria-label="链接预览"
      data-compact={preview?.placement.compact || undefined}
      side={preview?.placement.side ?? "bottom"} sideOffset={previewGap} sticky="always" hideWhenDetached
      collisionBoundary={preview ? document.documentElement : []}
      collisionPadding={preview?.placement.padding ?? 0}>
      {open && <LinkDetails key={normalized} url={new URL(normalized)} label={label?.trim() || preview?.text || ""}
        source={match} onOpen={() => {
          dismiss();
          // Delegate to the same anchor so the user's browser preference still applies.
          anchor.current?.click();
        }} />}
    </GlimpseContent>
  </Glimpse>;
}
