import AntImage from "antd/es/image";
import { clsx } from "clsx";
import { FileText, Image, Paperclip, X } from "lucide-react";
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

export type AttachmentData = {
  id: string;
  type: "file";
  mediaType: string;
  filename?: string;
  url: string;
  previewUrl?: string;
};
export type AttachmentVariant = "generated" | "grid" | "inline" | "list";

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
const imagePreviewClassNames = {
  popup: {
    root: "ai-chat-image-preview",
    mask: "ai-chat-image-preview__mask",
    footer: "ai-chat-image-preview__footer",
    actions: "ai-chat-image-preview__actions",
    close: "ai-chat-image-preview__close",
  },
};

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
      {variant === "generated" ? (
        <AntImage.PreviewGroup
          classNames={imagePreviewClassNames}
          preview={{ getContainer: getImagePreviewContainer }}
        >
          {content}
        </AntImage.PreviewGroup>
      ) : content}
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
  ...props
}, ref) {
  const { variant } = useContext(AttachmentsContext);
  const context = useMemo(
    () => ({ data, mediaCategory: getMediaCategory(data), onPreview, onRemove, variant }),
    [data, onPreview, onRemove, variant],
  );

  return (
    <AttachmentContext.Provider value={context}>
      <div className={clsx("ai-element-attachment", className)} ref={ref} {...props}>
        {children}
      </div>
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
  const Icon = mediaCategory === "image" ? Image : mediaCategory === "document" ? FileText : Paperclip;

  if (mediaCategory === "image" && data.url) {
    return (
      <div className={clsx("ai-element-attachment__preview", className)} {...props}>
        <AntImage
          alt={data.filename ?? "图片附件"}
          classNames={imagePreviewClassNames}
          preview={{
            getContainer: getImagePreviewContainer,
            src: data.previewUrl ?? data.url,
          }}
          src={data.url}
        />
      </div>
    );
  }

  return (
    <button
      aria-label={onPreview ? `预览 ${data.filename ?? "图片附件"}` : undefined}
      className={clsx("ai-element-attachment__preview", className)}
      disabled={!onPreview}
      onClick={onPreview}
      type="button"
    >
      {fallbackIcon ?? <Icon size={variant === "inline" ? 13 : 16} />}
    </button>
  );
}

export function ImageGenerationPlaceholders() {
  return (
    <div
      aria-label="正在生成图片"
      className="ai-element-attachments ai-element-attachments--generated ai-element-attachments--generating"
      role="status"
    >
      {Array.from({ length: 2 }, (_, index) => (
        <div
          aria-hidden="true"
          className="ai-element-attachment ai-chat-image-generation-slot"
          key={index}
        >
          <AntImage
            className="ai-chat-image-generation-placeholder"
            height="100%"
            placeholder={{ progress: true }}
            preview={false}
            width="100%"
          />
        </div>
      ))}
    </div>
  );
}

export type AttachmentInfoProps = HTMLAttributes<HTMLDivElement> & {
  showMediaType?: boolean;
};

export function AttachmentInfo({ className, showMediaType = false, ...props }: AttachmentInfoProps) {
  const { data, variant } = useAttachmentContext();
  if (variant === "grid" || variant === "generated") return null;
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
