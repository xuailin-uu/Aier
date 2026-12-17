import { fileDrag } from "../../lib/chat-drag";
import { storedFile } from "./chat-drop-files";
import AntImage from "antd/es/image";
import Skeleton from "antd/es/skeleton";
import { Download, ImageOff } from "lucide-react";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import { MessageAction } from "../../components/ai-elements";
import { AgentActivityIcon } from "./AgentActivityIcon";
import { commands, type AiChatAttachment } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { observeElementNearViewport } from "./image-lazy-visibility";
import { useSaveGeneratedImage } from "./save-generated-image";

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
  },
};

const imagePreviewRootSelector = ".ai-chat-image-preview";
const imagePreviewImageSelector = ".ant-image-preview-img";

const emptyResource: GeneratedImageResource = {
  error: null,
  loading: false,
  url: "",
};

const generatedImageSkeletonStyles = {
  root: { display: "block", width: "100%", height: "100%" },
  content: { width: "100%", height: "100%" },
} as const;

function getImagePreviewContainer(): HTMLElement {
  return document.body;
}

function useImagePreviewSwitchPosition(open: boolean, current: number) {
  const updateFrameRef = useRef<number | null>(null);
  const updatePosition = useCallback(() => {
    const root = document.querySelector<HTMLElement>(imagePreviewRootSelector);
    const image = root?.querySelector<HTMLImageElement>(imagePreviewImageSelector);
    if (!root || !image) return;
    const rootRect = root.getBoundingClientRect();
    const imageRect = image.getBoundingClientRect();
    if (rootRect.width <= 0 || imageRect.width <= 0 || imageRect.height <= 0) return;
    const imageLeft = Math.max(0, Math.min(rootRect.width, imageRect.left - rootRect.left));
    const imageRight = Math.max(
      imageLeft,
      Math.min(rootRect.width, imageRect.right - rootRect.left),
    );
    root.style.setProperty("--ai-chat-image-preview-image-left", `${imageLeft}px`);
    root.style.setProperty("--ai-chat-image-preview-image-right", `${imageRight}px`);
    root.dataset.switchPositioned = "true";
  }, []);
  const schedulePositionUpdate = useCallback(() => {
    if (updateFrameRef.current !== null) {
      window.cancelAnimationFrame(updateFrameRef.current);
    }
    updateFrameRef.current = window.requestAnimationFrame(() => {
      updateFrameRef.current = null;
      updatePosition();
    });
  }, [updatePosition]);

  useEffect(() => {
    if (!open) return;
    let image: HTMLImageElement | null = null;
    let resizeObserver: ResizeObserver | null = null;
    const connectFrame = window.requestAnimationFrame(() => {
      const root = document.querySelector<HTMLElement>(imagePreviewRootSelector);
      image = root?.querySelector<HTMLImageElement>(imagePreviewImageSelector) ?? null;
      if (!image) return;
      image.addEventListener("load", schedulePositionUpdate);
      if (typeof ResizeObserver !== "undefined") {
        resizeObserver = new ResizeObserver(schedulePositionUpdate);
        resizeObserver.observe(image);
      }
      schedulePositionUpdate();
    });
    window.addEventListener("resize", schedulePositionUpdate);
    return () => {
      window.cancelAnimationFrame(connectFrame);
      if (updateFrameRef.current !== null) {
        window.cancelAnimationFrame(updateFrameRef.current);
        updateFrameRef.current = null;
      }
      window.removeEventListener("resize", schedulePositionUpdate);
      image?.removeEventListener("load", schedulePositionUpdate);
      resizeObserver?.disconnect();
      document
        .querySelector<HTMLElement>(imagePreviewRootSelector)
        ?.removeAttribute("data-switch-positioned");
    };
  }, [current, open, schedulePositionUpdate]);

  return schedulePositionUpdate;
}

export function shouldShowGeneratedImageThumbnails(
  attachmentCount: number,
  generating: boolean,
): boolean {
  return generating ? attachmentCount > 0 : attachmentCount > 1;
}

async function generatedAttachmentUrl(attachmentId: string): Promise<string> {
  const preview = await commandData(
    commands.readAiChatAttachment({ attachmentId }),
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
    void generatedAttachmentUrl(attachment.id)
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
  }, [attachment.id, attachment.kind, isVisible, onResourceChange, retryVersion]);

  if (resource.loading || (!resource.url && !resource.error)) return null;
  let ariaLabel = `显示 ${attachment.fileName}`;
  if (disabled) ariaLabel = `${attachment.fileName} 已生成，等待全部图片完成`;
  else if (resource.error) ariaLabel = `重新加载 ${attachment.fileName}`;
  else if (selected) ariaLabel = `当前显示 ${attachment.fileName}`;

  return (
    <button
      aria-label={ariaLabel}
      aria-pressed={selected}
      {...fileDrag(attachment.fileName, () => storedFile(attachment.id))}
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
        <img draggable={false} alt="" src={resource.url} />
      ) : (
        <ImageOff aria-hidden="true" size={18} />
      )}
    </button>
  );
}

export function GeneratedImageGallery({
  attachments,
  generating,
}: GeneratedImageGalleryProps) {
  const saveImage = useSaveGeneratedImage();
  const galleryRef = useRef<HTMLDivElement>(null);
  const [isVisible, setIsVisible] = useState(false);
  const [resources, setResources] = useState<Record<string, GeneratedImageResource>>({});
  const [retryVersions, setRetryVersions] = useState<Record<string, number>>({});
  const [previewOpen, setPreviewOpen] = useState(false);
  const [selectedAttachmentId, setSelectedAttachmentId] = useState<string | null>(
    attachments[0]?.id ?? null,
  );
  const attachmentIds = useMemo(
    () => new Set(attachments.map((attachment) => attachment.id)),
    [attachments],
  );

  useEffect(() => {
    if (isVisible) return;
    const gallery = galleryRef.current;
    if (!gallery) {
      setIsVisible(true);
      return;
    }
    return observeElementNearViewport(gallery, () => setIsVisible(true));
  }, [isVisible]);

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
  const schedulePreviewSwitchPosition = useImagePreviewSwitchPosition(
    previewOpen,
    selectedIndex,
  );
  const showThumbnails = shouldShowGeneratedImageThumbnails(
    attachments.length,
    generating,
  );

  return (
    <div
      aria-busy={generating || (!selectedImage && !selectedResource?.error)}
      aria-label={
        generating
          ? `正在生成图片，已完成 ${attachments.length} 张`
          : `生成图片，共 ${attachments.length} 张`
      }
      className={`ai-chat-generated-gallery${showThumbnails ? " ai-chat-generated-gallery--with-thumbnails" : ""}`}
      ref={galleryRef}
      role="group"
    >
      <div className="ai-chat-generated-gallery__main"
        {...(selectedImage && !generating ? fileDrag(selectedImage.attachment.fileName,
          () => storedFile(selectedImage.attachment.id)) : {})}>
        {generating ? (
          <div className="ai-chat-generated-gallery__progress" role="status" aria-label="正在生成图片">
            <AgentActivityIcon name="image-generation" playing />
          </div>
        ) : !selectedImage && !selectedResource?.error ? (
          <div className="ai-chat-generated-gallery__skeleton" role="status">
            <Skeleton.Image active styles={generatedImageSkeletonStyles} />
            <span className="sr-only">正在加载生成图片</span>
          </div>
        ) : selectedImage ? (
          <AntImage.PreviewGroup
            classNames={imagePreviewClassNames}
            items={readyImages.map(({ attachment, url }) => ({
              alt: attachment.fileName,
              src: url,
            }))}
            preview={{
              afterOpenChange: (open) => {
                if (open) schedulePreviewSwitchPosition();
              },
              current: selectedIndex,
              getContainer: getImagePreviewContainer,
              onChange: (current) => {
                const next = readyImages[current];
                if (next) setSelectedAttachmentId(next.attachment.id);
              },
              onOpenChange: (open) => setPreviewOpen(open),
              onTransform: schedulePreviewSwitchPosition,
            }}
          >
            <AntImage
              draggable={false}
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
        {selectedImage && !generating && (
          <MessageAction
            className="ai-chat-generated-gallery__save"
            disabled={saveImage.isPending}
            onClick={() => saveImage.mutate(selectedImage.attachment.id)}
            tooltip="保存原图"
          >
            <Download aria-hidden="true" size={14} />
          </MessageAction>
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
