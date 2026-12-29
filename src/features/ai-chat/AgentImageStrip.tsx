import { useRunEvidence } from "./TeamRunContext";
import { fileDrag } from "../../lib/chat-drag";
import { imageFile } from "./chat-drop-files";
import { useQuery } from "@tanstack/react-query";
import AntImage from "antd/es/image";
import { ChevronLeft, ChevronRight, ImageOff, LoaderCircle } from "lucide-react";
import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";

import { MessageAction } from "../../components/ai-elements";
import { errorMessage } from "../local-terminal/ipc";
import type { ToolStageModel } from "./agent-execution-model";
import { observeElementNearViewport } from "./image-lazy-visibility";

export type ImageOwner = { conversationId: string; messageId: string };
export const AgentImageOwner = createContext<ImageOwner | undefined>(undefined);
export type AgentPicture = { id: string; name: string; url?: string };

function inlineImages(output: string): string[] {
  let value: unknown;
  try { value = JSON.parse(output); } catch { value = output; }
  const blocks = Array.isArray(value) ? value : value && typeof value === "object" && "content" in value
    && Array.isArray(value.content) ? value.content : [value];
  return blocks.flatMap((block: unknown) => {
    let url: unknown = block;
    if (block && typeof block === "object") {
      if ("data" in block && "mimeType" in block && typeof block.data === "string") {
        url = "data:" + block.mimeType + ";base64," + block.data;
      } else if ("image_url" in block) {
        const image = block.image_url;
        url = image && typeof image === "object" && "url" in image ? image.url : image;
      } else if ("dataUrl" in block) url = block.dataUrl;
      else if ("imageUrl" in block) url = block.imageUrl;
      else if ("preview" in block) url = block.preview;
      else if ("url" in block) url = block.url;
    }
    return typeof url === "string" && /^data:image\/(png|jpe?g|gif|webp|avif|bmp);base64,[a-z0-9+/]+=*$/i.test(url) ? [url] : [];
  });
}

export function toolPictures(tool: ToolStageModel): AgentPicture[] {
  const { call, file } = tool;
  if (call.status !== "completed" || tool.icon !== "image-scanning" || call.name === "analyze_image") return [];
  const name = file?.name ?? "图片";
  const urls = call.output ? inlineImages(call.output) : [];
  if (urls.length) return urls.map((url, index) => ({ id: call.id + ":" + index, name, url }));
  return (call.name === "read_file" || call.name === "view_image") ? [{ id: call.id, name }] : [];
}

function Picture({ item, owner, active, onResource }: {
  item: AgentPicture; owner: ImageOwner | undefined; active: boolean;
  onResource: (id: string, url: string | null | undefined) => void;
}) {
  const evidence = useRunEvidence();
  const container = useRef<HTMLDivElement>(null);
  const [visible, setVisible] = useState(false);
  const [broken, setBroken] = useState(false);
  useEffect(() => {
    if (container.current && !item.url) return observeElementNearViewport(container.current, () => setVisible(true));
  }, [item.url]);
  useEffect(() => {
    if (active) {
      setVisible(true);
      container.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }, [active]);
  const { id } = item;
  const image = useQuery({
    queryKey: [evidence.key("agent-image"), owner?.conversationId, owner?.messageId, id],
    enabled: !!owner && visible && !item.url,
    queryFn: async context => {
      if (!owner) return null;
      const { conversationId, messageId } = owner;
      const preview = await evidence.read(context, () => evidence.image(conversationId, messageId, id));
      return preview?.kind === "image" ? preview.dataUrl : null;
    },
    gcTime: 0, staleTime: Infinity, retry: false, refetchOnWindowFocus: false,
  });
  const url = item.url ?? image.data;
  const failed = image.isError || broken || url === null || (!owner && !url);
  useEffect(() => {
    onResource(id, failed ? null : url);
    return () => onResource(id, undefined);
  }, [id, url, failed, onResource]);
  return <div ref={container} className="ai-chat-agent-picture" title={item.name}
    {...(url && !broken ? fileDrag(item.name, () => imageFile(url, item.name)) : {})}>
    {url && !broken ? <AntImage draggable={false} alt={item.name} src={url} onError={() => setBroken(true)} />
      : failed
        ? <button className="button button--quiet" type="button"
            title={image.isError ? errorMessage(image.error) : "此图片的快照不可用，点击重试"}
            onClick={() => { setBroken(false); if (owner && !item.url) void image.refetch(); }}>
            <ImageOff size={16} />无法预览
          </button>
        : <LoaderCircle className="is-spinning" aria-label="正在加载图片" size={16} />}
  </div>;
}

export function AgentImageStrip({ items, owner, label = "查看图片" }: {
  items: AgentPicture[]; owner?: ImageOwner; label?: string;
}) {
  const context = useContext(AgentImageOwner);
  const viewport = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState<number | null>(null);
  const [resources, setResources] = useState(() => new Map<string, string | null>());
  const onResource = useCallback((id: string, url: string | null | undefined) => {
    setResources(current => {
      if (current.get(id) === url) return current;
      const next = new Map(current);
      if (url === undefined) next.delete(id);
      else next.set(id, url);
      return next;
    });
  }, []);
  // Preview order follows the calls, even when later thumbnails finish loading first.
  const images = items.map(item => ({ alt: item.name, src: item.url ?? resources.get(item.id) ?? "" }));
  const [edges, setEdges] = useState({ start: true, end: true });
  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const measure = () => setEdges({
      start: element.scrollLeft <= 1, end: element.scrollLeft + element.clientWidth >= element.scrollWidth - 1,
    });
    const resize = new ResizeObserver(measure);
    resize.observe(element);
    for (const child of element.children) resize.observe(child);
    element.addEventListener("scroll", measure);
    measure();
    return () => { resize.disconnect(); element.removeEventListener("scroll", measure); };
  }, [items.length, resources]);
  const move = (direction: number) => {
    const element = viewport.current;
    if (!element) return;
    const left = element.getBoundingClientRect().left;
    const offsets = Array.from(element.children, child => child.getBoundingClientRect().left - left);
    const delta = direction > 0 ? offsets.find(offset => offset > 1) : offsets.reverse().find(offset => offset < -1);
    if (delta !== undefined) element.scrollBy({ left: delta });
  };
  return <div className="ai-chat-agent-pictures" role="group" aria-label={label} data-single={items.length === 1}>
    {items.length > 1 && <MessageAction tooltip="上一张图片" disabled={edges.start} onClick={() => move(-1)}><ChevronLeft size={16} /></MessageAction>}
    <div ref={viewport} className="ai-chat-agent-pictures__row">
      <AntImage.PreviewGroup items={images} preview={{
        onOpenChange: open => { if (!open) setActive(null); },
        onChange: index => setActive(index),
        imageRender: (node, info) => {
          const item = items[info.current];
          if (!item || images[info.current]?.src) return node;
          return resources.get(item.id) === null ? <span>图片无法预览</span>
            : <LoaderCircle className="is-spinning" aria-label="正在加载图片" size={16} />;
        },
      }}>
        {items.map((item, index) => <Picture key={item.id} item={item} owner={owner ?? context}
          active={index === active} onResource={onResource} />)}
      </AntImage.PreviewGroup>
    </div>
    {items.length > 1 && <MessageAction tooltip="下一张图片" disabled={edges.end} onClick={() => move(1)}><ChevronRight size={16} /></MessageAction>}
  </div>;
}
