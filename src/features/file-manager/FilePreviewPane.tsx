import type { ExplorerHandoff } from "../../lib/ipc/bindings";
import { useWorkspaceActivity } from "../../lib/workspace-resources";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { WorkbookPreview } from "./WorkbookPreview";
import { useQuery } from "@tanstack/react-query";
import { toast } from "sonner";
import { Clock3, CircleAlert, ExternalLink, FileQuestion, FolderOpen, HardDrive, LoaderCircle, ZoomIn, ZoomOut } from "lucide-react";

import type { DirectoryEntry, FilePreview, SaveTextFileResponse } from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { FileManagerIcon } from "./FileManagerIcon";
import { FileContentPreview, TextCodeEditor } from "../../components/editors";
import { FileTextEditor, type EditorFormat } from "./FileTextEditor";
import { fileCommandData, fileErrorMessage } from "./ipc";
import { formatFileSize, formatModifiedAt } from "./model";

const MAX_EDITABLE_TEXT_BYTES = 4 * 1024 * 1024;
const MIN_IMAGE_ZOOM = 25;
const MAX_IMAGE_ZOOM = 400;
const IMAGE_ZOOM_STEP = 25;
const FIT_IMAGE_ZOOM = 100;
const ignore = () => undefined;

type PreviewProps = {
  position: ExplorerHandoff;
  entry: DirectoryEntry | null;
  onEntrySaved: (entryRef: string, response: SaveTextFileResponse) => void;
};

export function FilePreviewPane(props: PreviewProps) {
  // A host entryRef identifies one path within one authorized directory scope.
  // A late preview response or retained editor must never follow a new selection.
  return <EntryPreview key={props.entry?.entryRef} {...props} />;
}

function EntryPreview({ position, entry, onEntrySaved }: PreviewProps) {
  const [heldFormat, setHeldFormat] = useState<EditorFormat | null>(null);
  const active = useWorkspaceActivity();
  const previewQuery = useQuery({
    queryKey: ["file-preview", entry?.entryRef],
    queryFn: () => fileCommandData(commands.readFilePreview({ entryRef: entry!.entryRef })),
    enabled: active && Boolean(entry && !entry.isDirectory),
    retry: false,
    staleTime: 30_000,
    // Retain only the active preview, which can hold up to 50 MiB before encoding.
    gcTime: 0,
  });

  const reveal = () => {
    if (!entry) return;
    void fileCommandData(commands.revealEntry({ entryRef: entry.entryRef })).catch((error) =>
      toast.error(fileErrorMessage(error)),
    );
  };

  if (!entry) {
    return (
      <section className="file-preview-pane file-preview-pane--empty" aria-label="文件预览">
        <header className="file-preview-header">
          <FileQuestion size={24} aria-hidden="true" />
          <strong>文件预览</strong>
        </header>
        <div className="file-preview-content">
          <div className="empty-panel file-preview-placeholder">
            <FileQuestion size={24} aria-hidden="true" />
            <strong>选择文件以预览</strong>
            <span>支持代码、CSV、Office 文档、图片、PDF、音频和视频。</span>
          </div>
        </div>
      </section>
    );
  }

  // A refresh may report a missing file or a new file type. It cannot
  // supersede a live draft, a pending save or local undo/search state.
  const editable = !entry.isDirectory && !previewQuery.isError &&
    (previewQuery.data?.kind === "text" || previewQuery.data?.kind === "webpage") &&
    (entry.sizeBytes ?? 0) <= MAX_EDITABLE_TEXT_BYTES;
  const format = heldFormat ?? (previewQuery.data?.mimeType?.startsWith("text/csv") ? "csv" : "text");
  const editing = heldFormat !== null || editable;
  if (!active && !editing) return null;
  const revealButton = (
    <button
      className="icon-button"
      type="button"
      title="在资源管理器中定位"
      aria-label="在资源管理器中定位"
      onClick={reveal}
    >
      <ExternalLink size={16} />
    </button>
  );

  return (
    <section className="file-preview-pane" aria-label={`${entry.name} 预览`}>
      {!editing && <header className="file-preview-header">
        <FileManagerIcon entry={entry} size={24} />
        <div className="file-preview-header__identity">
          <strong
            title={`${entry.displayPath}\n${formatFileSize(entry.sizeBytes)} · ${formatModifiedAt(entry.createdAt ?? null)}`}
          >
            {entry.name}
          </strong>
        </div>
        <dl className="file-preview-header__meta" aria-label="文件属性">
          <div title="文件大小">
            <dt>
              <HardDrive size={13} aria-hidden="true" />
              <span>大小</span>
            </dt>
            <dd>{formatFileSize(entry.sizeBytes)}</dd>
          </div>
          <div title="创建日期">
            <dt>
              <Clock3 size={13} aria-hidden="true" />
              <span>创建日期</span>
            </dt>
            <dd>{formatModifiedAt(entry.createdAt ?? null)}</dd>
          </div>
        </dl>
        {revealButton}
      </header>}
      <div className="file-preview-content">
        {editing ? (
          <FileTextEditor position={position} entry={entry} format={format}
            onHoldChange={setHeldFormat} onSaved={onEntrySaved} revealButton={revealButton} />
        ) : entry.isDirectory ? (
          <div className="empty-panel file-preview-placeholder">
            <FolderOpen size={24} aria-hidden="true" />
            <span>文件夹已就绪，可在左侧继续浏览。</span>
          </div>
        ) : previewQuery.isPending ? (
          <div className="loading-state file-preview-placeholder" role="status">
            <LoaderCircle className="is-spinning" size={24} aria-hidden="true" />
            <span>正在加载预览…</span>
          </div>
        ) : previewQuery.isError ? (
          <div className="empty-panel file-preview-placeholder file-preview-placeholder--error" role="alert">
            <CircleAlert size={24} aria-hidden="true" />
            <strong>无法加载预览</strong>
            <span>{fileErrorMessage(previewQuery.error)}</span>
            <button
              className="button button--secondary"
              type="button"
              disabled={previewQuery.isFetching}
              onClick={() => void previewQuery.refetch()}
            >
              重试预览
            </button>
          </div>
        ) : (
          <PreviewBody reveal={reveal} preview={previewQuery.data} entry={entry} />
        )}
      </div>
    </section>
  );
}

function PreviewBody({ reveal, preview, entry }: {
  reveal: () => void;
  preview: FilePreview;
  entry: DirectoryEntry;
}) {
  switch (preview.kind) {
    case "webpage":
    case "text": {
      const csv = preview.mimeType?.startsWith("text/csv") === true;
      const text = preview.text ?? "";
      const locateOriginal = (
        <button className="button button--secondary" type="button" onClick={reveal}>定位原文件</button>
      );
      return csv ? (
        <WorkbookPreview key={entry.entryRef} content={text} format="csv"
          truncated={preview.truncated} truncatedAction={locateOriginal} />
      ) : (
        <section className="file-office-preview" key={entry.entryRef}>
          <div className="file-office-caption">
            <span role="status">只读预览{preview.truncated && " · 仅显示部分内容"}</span>
            {preview.truncated && locateOriginal}
          </div>
          <div className="file-text-editor__codemirror">
            <TextCodeEditor appearance="document" readOnly ariaLabel={entry.name} fileName={entry.name}
              initialValue={text} value={text} onChange={ignore} onSave={ignore} />
          </div>
        </section>
      );
    }
    case "officeText":
      return (
        <article key={entry.entryRef} className="file-office-preview">
          <div className="file-office-caption">正文预览{preview.truncated && " · 仅显示部分内容"}</div>
          <div className="file-office-text">{preview.text}</div>
        </article>
      );
    case "spreadsheet":
      return <WorkbookPreview key={entry.entryRef} content={preview.dataUrl?.split(",")[1] ?? ""} format="workbook" />;
    case "image":
      return <ImagePreview key={entry.entryRef} name={entry.name} source={preview.dataUrl ?? ""} />;
    case "pdf":
    case "audio":
    case "video": {
      const media = preview.kind === "video" || preview.kind === "audio";
      const source = preview.dataUrl ?? (media ? convertFileSrc(entry.entryRef, "toolboxmedia") : "");
      return (
        <FileContentPreview
          key={entry.entryRef}
          kind={preview.kind}
          name={entry.name}
          dataUrl={source}
          className={"file-preview-" + (preview.kind === "audio" ? "media" : preview.kind)}
        />
      );
    }
    case "directory":
    case "unsupported":
      return (
        <div className="empty-panel file-preview-placeholder">
          <FileQuestion size={28} aria-hidden="true" />
          <span>此格式暂不支持内置预览，可使用右上角按钮在资源管理器中定位。</span>
        </div>
      );
  }
}

type ImageTransform = { zoom: number; x: number; y: number };
const fittedImage: ImageTransform = { zoom: FIT_IMAGE_ZOOM, x: 0, y: 0 };

function ImagePreview({ name, source }: { name: string; source: string }) {
  const viewport = useRef<HTMLDivElement>(null);
  const frame = useRef<HTMLDivElement>(null);
  const drag = useRef<{ pointerId: number; x: number; y: number } | null>(null);
  const [dragging, setDragging] = useState(false);
  const [view, setView] = useState(fittedImage);
  const { zoom, x, y } = view;
  const style = {
    "--file-image-zoom": zoom / FIT_IMAGE_ZOOM,
    "--file-image-x": x + "px",
    "--file-image-y": y + "px",
  } as CSSProperties;

  function constrain(view: ImageTransform): ImageTransform {
    const box = frame.current;
    const image = box?.querySelector("img");
    if (!box || !image?.naturalWidth || view.zoom <= FIT_IMAGE_ZOOM) {
      return view.x || view.y ? { ...view, x: 0, y: 0 } : view;
    }
    const scale = Math.min(box.clientWidth / image.naturalWidth, box.clientHeight / image.naturalHeight)
      * view.zoom / FIT_IMAGE_ZOOM;
    const maxX = Math.max(0, (image.naturalWidth * scale - box.clientWidth) / 2);
    const maxY = Math.max(0, (image.naturalHeight * scale - box.clientHeight) / 2);
    const x = Math.max(-maxX, Math.min(maxX, view.x));
    const y = Math.max(-maxY, Math.min(maxY, view.y));
    return x === view.x && y === view.y ? view : { ...view, x, y };
  }

  function changeZoom(step: number, anchorX = 0, anchorY = 0) {
    setView(current => {
      const zoom = Math.max(MIN_IMAGE_ZOOM, Math.min(MAX_IMAGE_ZOOM, current.zoom + step));
      if (zoom === current.zoom) return current;
      const ratio = zoom / current.zoom;
      return constrain({ zoom, x: anchorX + (current.x - anchorX) * ratio, y: anchorY + (current.y - anchorY) * ratio });
    });
  }

  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey || !event.deltaY) return;
      event.preventDefault();
      const bounds = element.getBoundingClientRect();
      changeZoom(-Math.sign(event.deltaY) * IMAGE_ZOOM_STEP,
        event.clientX - bounds.left - bounds.width / 2,
        event.clientY - bounds.top - bounds.height / 2);
    };
    const observer = new ResizeObserver(() => setView(constrain));
    observer.observe(element);
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      observer.disconnect();
      element.removeEventListener("wheel", onWheel);
    };
  }, []);

  return (
    <div className="file-image-preview" style={style}>
      <div className="file-image-preview__controls" role="group" aria-label="图片缩放">
        <button className="icon-button" type="button" title="缩小" aria-label="缩小"
          disabled={zoom <= MIN_IMAGE_ZOOM} onClick={() => changeZoom(-IMAGE_ZOOM_STEP)}>
          <ZoomOut size={16} aria-hidden="true" />
        </button>
        <button className="button button--secondary file-image-preview__reset" type="button" title="适应窗口"
          aria-label={"适应窗口，当前缩放 " + zoom + "%"} onClick={() => setView(fittedImage)}>
          {zoom}%
        </button>
        <button className="icon-button" type="button" title="放大" aria-label="放大"
          disabled={zoom >= MAX_IMAGE_ZOOM} onClick={() => changeZoom(IMAGE_ZOOM_STEP)}>
          <ZoomIn size={16} aria-hidden="true" />
        </button>
      </div>
      <div ref={viewport} className="file-image-preview__viewport" data-pannable={zoom > FIT_IMAGE_ZOOM} data-dragging={dragging}
        onDragStart={event => event.preventDefault()}
        onPointerDown={event => {
          if (event.button !== 0 || drag.current || zoom <= FIT_IMAGE_ZOOM || !frame.current?.querySelector("img")) return;
          event.preventDefault();
          event.currentTarget.setPointerCapture(event.pointerId);
          drag.current = { pointerId: event.pointerId, x: event.clientX, y: event.clientY };
          setDragging(true);
        }}
        onPointerMove={event => {
          const previous = drag.current;
          if (previous?.pointerId !== event.pointerId) return;
          const dx = event.clientX - previous.x;
          const dy = event.clientY - previous.y;
          drag.current = { ...previous, x: event.clientX, y: event.clientY };
          setView(current => constrain({ ...current, x: current.x + dx, y: current.y + dy }));
        }}
        onLostPointerCapture={event => {
          if (drag.current?.pointerId !== event.pointerId) return;
          drag.current = null;
          setDragging(false);
        }}>
        <div ref={frame} className="file-image-preview__frame">
          <FileContentPreview kind="image" name={name} dataUrl={source} className="file-preview-image" />
        </div>
      </div>
    </div>
  );
}
