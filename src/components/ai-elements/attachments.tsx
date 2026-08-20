import { clsx } from "clsx";
import { FileText, Image, LoaderCircle, Paperclip, X } from "lucide-react";
import { Dialog } from "radix-ui";
import {
  createContext,
  forwardRef,
  useContext,
  useEffect,
  useMemo,
  useState,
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
  return (
    <AttachmentsContext.Provider value={context}>
      <div
        className={clsx("ai-element-attachments", `ai-element-attachments--${variant}`, className)}
        {...props}
      >
        {children}
      </div>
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

export type AttachmentPreviewProps = ComponentProps<"button"> & {
  fallbackIcon?: ReactNode;
};

export function AttachmentPreview({
  className,
  fallbackIcon,
  ...props
}: AttachmentPreviewProps) {
  const { data, mediaCategory, onPreview, variant } = useAttachmentContext();
  const Icon = mediaCategory === "image" ? Image : mediaCategory === "document" ? FileText : Paperclip;
  const content = mediaCategory === "image" && data.url
    ? <img alt={data.filename ?? "图片附件"} src={data.url} />
    : fallbackIcon ?? <Icon size={variant === "inline" ? 13 : 16} />;

  return (
    <button
      aria-label={onPreview ? `预览 ${data.filename ?? "图片附件"}` : undefined}
      className={clsx("ai-element-attachment__preview", className)}
      disabled={!onPreview}
      onClick={onPreview}
      type="button"
      {...props}
    >
      {content}
    </button>
  );
}

export type AttachmentPreviewDialogProps = {
  data: AttachmentData | null;
  error?: string | null;
  loading?: boolean;
  onOpenChange: (open: boolean) => void;
};

export function AttachmentPreviewDialog({
  data,
  error = null,
  loading = false,
  onOpenChange,
}: AttachmentPreviewDialogProps) {
  const [imageFailed, setImageFailed] = useState(false);
  const imageUrl = data?.url ?? "";
  useEffect(() => setImageFailed(false), [imageUrl]);
  const showImage = imageUrl.length > 0 && !imageFailed;

  return (
    <Dialog.Root open={data !== null} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="ai-element-attachment-dialog__overlay" />
        <Dialog.Content className="ai-element-attachment-dialog__content">
          <Dialog.Title className="sr-only">{data?.filename ?? "图片附件预览"}</Dialog.Title>
          <Dialog.Description className="sr-only">
            图片附件大图预览，按 Esc 或关闭按钮退出。
          </Dialog.Description>
          {showImage ? (
            <img
              alt={data?.filename ?? "图片附件"}
              onError={() => setImageFailed(true)}
              src={imageUrl}
            />
          ) : loading ? (
            <div className="ai-element-attachment-dialog__state">
              <LoaderCircle aria-hidden className="ai-element-attachment__loading" size={22} />
              <span>正在加载图片…</span>
            </div>
          ) : (
            <div className="ai-element-attachment-dialog__state">
              {error ?? (imageFailed ? "图片内容无法解码" : "图片无法预览")}
            </div>
          )}
          {showImage && loading && (
            <div className="ai-element-attachment-dialog__status">
              <LoaderCircle aria-hidden className="ai-element-attachment__loading" size={16} />
              <span>正在加载原图…</span>
            </div>
          )}
          {showImage && error && !loading && (
            <div className="ai-element-attachment-dialog__status is-error">{error}</div>
          )}
          <Dialog.Close className="ai-element-attachment-dialog__close" aria-label="关闭图片预览">
            <X size={18} />
          </Dialog.Close>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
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
