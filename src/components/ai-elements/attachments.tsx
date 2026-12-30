import AntImage from "antd/es/image";
import { clsx } from "clsx";
import { File, FileText, Image, Paperclip, Play, Video, X } from "lucide-react";
import { Tooltip } from "radix-ui";
import {
  createContext,
  forwardRef,
  useContext,
  useMemo,
  type ComponentProps,
  type HTMLAttributes,
  type MouseEvent,
  type ReactNode,
} from "react";

import { resolveVscodeFileIconKey, VscodeFileIcon } from "../file-icons";
import { attachmentVideoType } from "../../lib/attachment-video-type";
import { useAttachmentFrame } from "./attachment-video";
import { attachmentName, attachmentSize } from "./attachment-label";

export type AttachmentData = {
  id: string;
  type: "file";
  mediaType: string;
  filename?: string;
  byteSize?: number;
  readVideo?: () => Promise<string>;
  url: string;
  previewUrl?: string;
};
export type AttachmentVariant = "grid" | "inline" | "list";

type AttachmentsContextValue = { variant: AttachmentVariant };
type AttachmentContextValue = {
  data: AttachmentData;
  mediaCategory: "image" | "document" | "unknown";
  onPreview: (() => void) | undefined;
  onRemove: (() => void) | undefined;
  variant: AttachmentVariant;
};

const AttachmentsContext = createContext<AttachmentsContextValue>({ variant: "inline" });
const AttachmentContext = createContext<AttachmentContextValue | null>(null);

function getImagePreviewContainer(): HTMLElement {
  return document.body;
}

function useAttachmentContext(): AttachmentContextValue {
  const context = useContext(AttachmentContext);
  if (!context) throw new Error("Attachment components must be used within Attachment");
  return context;
}

export function getMediaCategory(data: AttachmentData): AttachmentContextValue["mediaCategory"] {
  if (data.mediaType.startsWith("image/")) return "image";
  if (data.mediaType.startsWith("text/") || data.mediaType.startsWith("application/")) {
    return "document";
  }
  return "unknown";
}

export type AttachmentsProps = HTMLAttributes<HTMLDivElement> & {
  variant?: AttachmentVariant;
};

export function Attachments({
  variant = "grid",
  className,
  children,
  ...props
}: AttachmentsProps) {
  const context = useMemo(() => ({ variant }), [variant]);
  const content = (
    <div
      className={clsx("ai-element-attachments", `ai-element-attachments--${variant}`, className)}
      {...props}
    >
      {children}
    </div>
  );
  return (
    <AttachmentsContext.Provider value={context}>
      {variant === "grid" ? <Tooltip.Provider delayDuration={200} disableHoverableContent>{content}</Tooltip.Provider> : content}
    </AttachmentsContext.Provider>
  );
}

export type AttachmentProps = HTMLAttributes<HTMLDivElement> & {
  data: AttachmentData;
  onPreview?: () => void;
  onRemove?: () => void;
};

export const Attachment = forwardRef<HTMLDivElement, AttachmentProps>(function Attachment({
  data,
  onPreview,
  onRemove,
  className,
  children,
  title,
  ...props
}, ref) {
  const { variant } = useContext(AttachmentsContext);
  const context = useMemo(
    () => ({ data, mediaCategory: getMediaCategory(data), onPreview, onRemove, variant }),
    [data, onPreview, onRemove, variant],
  );

  const grid = variant === "grid";
  const filename = data.filename || "附件";
  const size = data.byteSize == null ? null : attachmentSize(data.byteSize);
  const tile = (
    <div
      className={clsx("ai-element-attachment", className)}
      ref={ref}
      title={grid ? undefined : title}
      role={grid ? "group" : undefined}
      aria-label={grid ? filename : undefined}
      tabIndex={grid && !onPreview && !(context.mediaCategory === "image" && data.url) ? 0 : undefined}
      {...props}
    >
      {children}
    </div>
  );
  return (
    <AttachmentContext.Provider value={context}>
      {grid ? (
        <Tooltip.Root>
          <Tooltip.Trigger asChild>{tile}</Tooltip.Trigger>
          <Tooltip.Portal>
            <Tooltip.Content className="ai-attachment-tooltip" sideOffset={6} collisionPadding={8}>
              <span>{attachmentName(filename)}</span>
              {size && <span>· {size}</span>}
              {title && <span className="ai-attachment-tooltip__error">{title}</span>}
              <Tooltip.Arrow />
            </Tooltip.Content>
          </Tooltip.Portal>
        </Tooltip.Root>
      ) : tile}
    </AttachmentContext.Provider>
  );
});

export type AttachmentPreviewProps = HTMLAttributes<HTMLDivElement> & {
  fallbackIcon?: ReactNode;
};

export function AttachmentPreview({
  className,
  fallbackIcon,
  ...props
}: AttachmentPreviewProps) {
  const { data, mediaCategory, onPreview, variant } = useAttachmentContext();
  const videoType = data.readVideo ? attachmentVideoType(data.filename ?? "") : undefined;
  const { ref, frame } = useAttachmentFrame(data.id, videoType, data.readVideo);
  const Icon = mediaCategory === "image" ? Image : mediaCategory === "document" ? FileText : Paperclip;

  if (videoType) {
    return (
      <div className="ai-element-attachment__preview" ref={ref} aria-busy={frame === undefined}>
        {frame ? (
          <>
            <img src={frame} alt={data.filename} draggable={false} />
            <span className="ai-attachment-video-mark" aria-label="视频"><Play size={10} fill="currentColor" /></span>
          </>
        ) : <Video size={28} aria-label={frame === "" ? "视频帧不可用" : "视频"} />}
      </div>
    );
  }

  if (mediaCategory === "image" && data.url) {
    return (
      <div className={clsx("ai-element-attachment__preview", className)} {...props}>
        <AntImage
          alt={data.filename ?? "图片附件"}
          preview={{
            getContainer: getImagePreviewContainer,
            src: data.previewUrl ?? data.url,
          }}
          src={data.url}
        />
      </div>
    );
  }

  if (variant === "grid" && !onPreview && mediaCategory !== "image") {
    const name = data.filename ?? "";
    const badge = /\.(pdf|xlsx?|docx?|pptx?|csv)$/i.exec(name)?.[1]?.toUpperCase();
    return (
      <div className={clsx("ai-element-attachment__preview", className)} {...props}>
        {fallbackIcon ?? (badge ? (
          <span className="ai-attachment-document" data-format={badge} aria-hidden="true">
            <File size={48} strokeWidth={1} />
            <strong>{badge}</strong>
          </span>
        ) : resolveVscodeFileIconKey(name, false) === "file" ? (
          <File size={40} strokeWidth={1.5} aria-hidden="true" />
        ) : <VscodeFileIcon name={name} isDirectory={false} size={40} />)}
      </div>
    );
  }

  return (
    <button
      aria-label={props["aria-label"] ?? (onPreview ? `预览 ${data.filename ?? "图片附件"}` : undefined)}
      className={clsx("ai-element-attachment__preview", className)}
      disabled={!onPreview}
      onClick={onPreview}
      type="button"
    >
      {fallbackIcon ?? <Icon size={variant === "inline" ? 13 : 16} />}
    </button>
  );
}

export type AttachmentInfoProps = HTMLAttributes<HTMLDivElement> & {
  showMediaType?: boolean;
};

export function AttachmentInfo({ className, showMediaType = false, ...props }: AttachmentInfoProps) {
  const { data, variant } = useAttachmentContext();
  if (variant === "grid") return null;
  return (
    <div className={clsx("ai-element-attachment__info", className)} {...props}>
      <span title={data.filename}>{data.filename ?? "附件"}</span>
      {showMediaType && <small>{data.mediaType}</small>}
    </div>
  );
}

export type AttachmentRemoveProps = ComponentProps<"button"> & {
  label?: string;
};

export function AttachmentRemove({
  children,
  className,
  label = "移除附件",
  onClick,
  type = "button",
  ...props
}: AttachmentRemoveProps) {
  const { onRemove } = useAttachmentContext();
  if (!onRemove) return null;

  const handleClick = (event: MouseEvent<HTMLButtonElement>) => {
    onClick?.(event);
    if (event.defaultPrevented) return;
    event.stopPropagation();
    onRemove();
  };

  return (
    <button
      aria-label={label}
      className={clsx("ai-element-attachment__remove", className)}
      onClick={handleClick}
      type={type}
      {...props}
    >
      {children ?? <X size={12} />}
    </button>
  );
}
