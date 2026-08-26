import AntImage from "antd/es/image";
import { Check, ImageOff } from "lucide-react";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import { ImageGenerationPlaceholders } from "../../components/ai-elements";
import { commands, type AiChatAttachment } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";

type GeneratedImageResource = {
  error: string | null;
  loading: boolean;
  url: string;
};

type GeneratedImageGalleryProps = {
  attachments: AiChatAttachment[];
  generating: boolean;
};

type GeneratedImageThumbnailProps = {
  attachment: AiChatAttachment;
  disabled: boolean;
  isVisible: boolean;
  onResourceChange: (attachmentId: string, resource: GeneratedImageResource) => void;
  onRetry: (attachmentId: string) => void;
  onSelect: (attachmentId: string) => void;
  retryVersion: number;
  selected: boolean;
};

const imagePreviewClassNames = {
  popup: {
    root: "ai-chat-image-preview",
    mask: "ai-chat-image-preview__mask",
    footer: "ai-chat-image-preview__footer",
    actions: "ai-chat-image-preview__actions",
    close: "ai-chat-image-preview__close",
  },
};

const emptyResource: GeneratedImageResource = {
  error: null,
  loading: false,
  url: "",
};

function getImagePreviewContainer(): HTMLElement {
  return document.body;
}

export function shouldShowGeneratedImageThumbnails(
  attachmentCount: number,
  generating: boolean,
): boolean {
  return generating ? attachmentCount > 0 : attachmentCount > 1;
}

async function generatedAttachmentUrl(attachment: AiChatAttachment): Promise<string> {
  const preview = await commandData(
    commands.readAiChatAttachment({ attachmentId: attachment.id }),
  );
  if (!preview.dataBase64) throw new Error("图片附件内容为空");
  return `data:${preview.mediaType};base64,${preview.dataBase64}`;
}

function GeneratedImageThumbnail({
  attachment,
  disabled,
  isVisible,
  onResourceChange,
  onRetry,
  onSelect,
  retryVersion,
  selected,
}: GeneratedImageThumbnailProps) {
  const [resource, setResource] = useState<GeneratedImageResource>(emptyResource);

  useEffect(() => {
    if (!isVisible || attachment.kind !== "image") return;
    let cancelled = false;
    const loadingResource = { error: null, loading: true, url: "" };
    setResource(loadingResource);
    onResourceChange(attachment.id, loadingResource);
    void generatedAttachmentUrl(attachment)
      .then((url) => {
        if (cancelled) return;
        const readyResource = { error: null, loading: false, url };
        setResource(readyResource);
        onResourceChange(attachment.id, readyResource);
      })
      .catch((error) => {
        if (cancelled) return;
        const failedResource = { error: errorMessage(error), loading: false, url: "" };
        setResource(failedResource);
        onResourceChange(attachment.id, failedResource);
      });
    return () => {
      cancelled = true;
    };
  }, [attachment, isVisible, onResourceChange, retryVersion]);

  if (resource.loading || (!resource.url && !resource.error)) return null;
  let ariaLabel = `显示 ${attachment.fileName}`;
  if (disabled) ariaLabel = `${attachment.fileName} 已生成，等待全部图片完成`;
  else if (resource.error) ariaLabel = `重新加载 ${attachment.fileName}`;
  else if (selected) ariaLabel = `当前显示 ${attachment.fileName}`;

  return (
    <button
      aria-label={ariaLabel}
      aria-pressed={selected}
      className="ai-chat-generated-gallery__thumbnail"
      disabled={disabled}
      onClick={() => {
        if (resource.error) onRetry(attachment.id);
        else onSelect(attachment.id);
      }}
      title={resource.error ?? attachment.fileName}
      type="button"
    >
      {resource.url ? (
        <img alt="" src={resource.url} />
      ) : (
        <ImageOff aria-hidden="true" size={18} />
      )}
      {selected && resource.url && (
        <span className="ai-chat-generated-gallery__selected" aria-hidden="true">
          <Check size={11} strokeWidth={3} />
        </span>
      )}
    </button>
  );
}

export function GeneratedImageGallery({
  attachments,
  generating,
}: GeneratedImageGalleryProps) {
  const galleryRef = useRef<HTMLDivElement>(null);
  const [isVisible, setIsVisible] = useState(false);
  const [resources, setResources] = useState<Record<string, GeneratedImageResource>>({});
  const [retryVersions, setRetryVersions] = useState<Record<string, number>>({});
  const [selectedAttachmentId, setSelectedAttachmentId] = useState<string | null>(
    attachments[0]?.id ?? null,
  );
  const attachmentIds = useMemo(
    () => new Set(attachments.map((attachment) => attachment.id)),
    [attachments],
  );

  useEffect(() => {
    const gallery = galleryRef.current;
    if (!gallery || typeof IntersectionObserver === "undefined") {
      setIsVisible(true);
      return;
    }
    const viewport = gallery.closest(".ai-element-conversation__viewport");
    const observer = new IntersectionObserver(
      ([entry]) => setIsVisible(Boolean(entry?.isIntersecting)),
      { root: viewport, rootMargin: "160px" },
    );
    observer.observe(gallery);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!selectedAttachmentId || !attachmentIds.has(selectedAttachmentId)) {
      setSelectedAttachmentId(attachments[0]?.id ?? null);
    }
    setResources((current) => {
      const retained = Object.fromEntries(
        Object.entries(current).filter(([attachmentId]) => attachmentIds.has(attachmentId)),
      );
      return Object.keys(retained).length === Object.keys(current).length ? current : retained;
    });
  }, [attachmentIds, attachments, selectedAttachmentId]);

  const handleResourceChange = useCallback(
    (attachmentId: string, resource: GeneratedImageResource) => {
      setResources((current) => {
        const previous = current[attachmentId];
        if (
          previous?.error === resource.error &&
          previous.loading === resource.loading &&
          previous.url === resource.url
        ) {
          return current;
        }
        return { ...current, [attachmentId]: resource };
      });
    },
    [],
  );
  const retryAttachment = useCallback((attachmentId: string) => {
    setRetryVersions((current) => ({
      ...current,
      [attachmentId]: (current[attachmentId] ?? 0) + 1,
    }));
  }, []);

  const readyImages = attachments.flatMap((attachment) => {
    const resource = resources[attachment.id];
    return resource?.url ? [{ attachment, url: resource.url }] : [];
  });
  const selectedImage =
    readyImages.find(({ attachment }) => attachment.id === selectedAttachmentId) ??
    readyImages[0] ??
    null;
  const selectedIndex = selectedImage
    ? readyImages.findIndex(({ attachment }) => attachment.id === selectedImage.attachment.id)
    : 0;
  const selectedResource = selectedAttachmentId
    ? resources[selectedAttachmentId]
    : undefined;
  const showThumbnails = shouldShowGeneratedImageThumbnails(
    attachments.length,
    generating,
  );

  return (
    <div
      aria-label={
        generating
          ? `正在生成图片，已完成 ${attachments.length} 张`
          : `生成图片，共 ${attachments.length} 张`
      }
      className={`ai-chat-generated-gallery${showThumbnails ? " ai-chat-generated-gallery--with-thumbnails" : ""}`}
      ref={galleryRef}
      role="group"
    >
      <div className="ai-chat-generated-gallery__main">
        {generating || (!selectedImage && !selectedResource?.error) ? (
          <ImageGenerationPlaceholders />
        ) : selectedImage ? (
          <AntImage.PreviewGroup
            classNames={imagePreviewClassNames}
            items={readyImages.map(({ attachment, url }) => ({
              alt: attachment.fileName,
              src: url,
            }))}
            preview={{
              current: selectedIndex,
              getContainer: getImagePreviewContainer,
              onChange: (current) => {
                const next = readyImages[current];
                if (next) setSelectedAttachmentId(next.attachment.id);
              },
            }}
          >
            <AntImage
              alt={selectedImage.attachment.fileName}
              src={selectedImage.url}
            />
          </AntImage.PreviewGroup>
        ) : (
          <button
            className="ai-chat-generated-gallery__error"
            onClick={() => {
              if (selectedAttachmentId) retryAttachment(selectedAttachmentId);
            }}
            title={selectedResource?.error ?? "图片加载失败"}
            type="button"
          >
            <ImageOff aria-hidden="true" size={24} />
            <span>重新加载图片</span>
          </button>
        )}
      </div>
      {showThumbnails && (
        <div className="ai-chat-generated-gallery__thumbnails" aria-label="生成图片缩略图">
          {attachments.map((attachment) => (
            <GeneratedImageThumbnail
              attachment={attachment}
              disabled={generating}
              isVisible={isVisible}
              key={attachment.id}
              onResourceChange={handleResourceChange}
              onRetry={retryAttachment}
              onSelect={setSelectedAttachmentId}
              retryVersion={retryVersions[attachment.id] ?? 0}
              selected={!generating && attachment.id === selectedImage?.attachment.id}
            />
          ))}
        </div>
      )}
      {!showThumbnails && (
        <div hidden>
          {attachments.map((attachment) => (
            <GeneratedImageThumbnail
              attachment={attachment}
              disabled={generating}
              isVisible={isVisible}
              key={attachment.id}
              onResourceChange={handleResourceChange}
              onRetry={retryAttachment}
              onSelect={setSelectedAttachmentId}
              retryVersion={retryVersions[attachment.id] ?? 0}
              selected={!generating && attachment.id === selectedImage?.attachment.id}
            />
          ))}
        </div>
      )}
    </div>
  );
}
