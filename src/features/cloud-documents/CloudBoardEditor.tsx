import { useEffect, useImperativeHandle, useMemo, useRef } from "react";
import { DrawnixEditor, type BoardSnapshot, type DrawnixEditorHandle } from "./editors/DrawnixEditor";
import type { DrawnixHostActions } from "./editors/drawnix-host";
import type { SnapshotEditorProps } from "./snapshot-editor";
import { useDocumentDarkMode } from "./use-document-theme";
import { boardImageType, normalizeBoardImages } from "./board-images";

/** Mounting is keyed by the page's document generation. */
export function CloudBoardEditor({ content, readOnly, disabled, onDirty, onSave, onOpen, onError, onStatus, ref }: SnapshotEditorProps) {
  const initial = useRef(content);
  const snapshot = useMemo(() => normalizeBoardImages(JSON.parse(initial.current) as BoardSnapshot), []);
  const buffer = useRef(content);
  const editor = useRef<DrawnixEditorHandle>(null);
  const dirty = useRef(false);
  const dark = useDocumentDarkMode();
  const preparingImage = useRef(false);
  const owner = useRef(true);
  useEffect(() => { owner.current = true; return () => { owner.current = false; }; }, []);
  useImperativeHandle(ref, () => ({
    async flush() {
      if (!dirty.current) return buffer.current;
      const value = editor.current?.snapshot() ?? snapshot;
      const serialized = JSON.stringify(normalizeBoardImages(value));
      if (new TextEncoder().encode(serialized).byteLength > 10 * 1024 * 1024) throw new Error("画板不能超过 10 MiB，请撤销部分内容后重试保存");
      buffer.current = serialized;
      dirty.current = false;
      return serialized;
    },
    hasPendingChanges: () => dirty.current,
  }), [snapshot]);
  const actions = useMemo<DrawnixHostActions>(() => ({
    save: onSave,
    ...(onOpen ? { open: onOpen } : {}),
    onError,
    async prepareImage(file) {
      if (file.size > 7 * 1024 * 1024) throw new Error("请选择不超过 7 MiB 的 PNG、JPEG 或 WebP 图片");
      if (preparingImage.current) throw new Error("正在处理图片，请稍后再插入");
      preparingImage.current = true;
      try {
        const type = boardImageType(new Uint8Array(await file.slice(0, 12).arrayBuffer()));
        const normalized = new File([file], file.name, { type, lastModified: file.lastModified });
        const image = await createImageBitmap(normalized);
        try {
          if (image.width > 8192 || image.height > 8192 || image.width * image.height > 16_777_216) throw new Error("图片尺寸超过画板限制");
        } finally { image.close(); }
        return owner.current ? normalized : null;
      } finally { preparingImage.current = false; }
    },
  }), [onSave, onOpen, onError]);
  return <div className="cloud-documents__native-editor" inert={disabled}>
    <DrawnixEditor onZoomChange={zoom => onStatus(`缩放 ${Math.round(zoom * 100)}%`)} ref={editor} initialSnapshot={snapshot} dark={dark} readOnly={readOnly} fileActions={actions}
      onDirty={() => { if (owner.current && !readOnly) { dirty.current = true; onDirty(); } }}
      onReady={ready => { if (ready && owner.current) onStatus(`缩放 ${Math.round(snapshot.viewport.zoom * 100)}%`); }} />
  </div>;
}
