import { Drawnix } from "@drawnix/drawnix";
import { BoardTransforms, ThemeColorMode, type PlaitBoard, type PlaitElement, type Viewport } from "@plait/core";
import { useEffect, useRef, type Ref } from "react";
import { useImperativeHandle } from "react";

import { disposeDrawnixResources, installDrawnixHost, type DrawnixHost, type DrawnixHostActions } from "./drawnix-host";

import "@drawnix/drawnix/index.css";
import "./editors.css";

/** Editor-native snapshot, not an IPC DTO. The library envelope is owned by Rust. */
export type BoardSnapshot = {
  type: "drawnix";
  version: 1;
  source: "web";
  elements: PlaitElement[];
  viewport: Viewport;
};

export type DrawnixEditorHandle = { snapshot: () => BoardSnapshot };
type Props = {
  initialSnapshot: BoardSnapshot;
  dark: boolean;
  readOnly?: boolean;
  onZoomChange?: (zoom: number) => void;
  fileActions?: DrawnixHostActions;
  onDirty: () => void;
  onReady?: (ready: boolean) => void;
  ref?: Ref<DrawnixEditorHandle>;
};

export function emptyBoard(): BoardSnapshot {
  return { type: "drawnix", version: 1, source: "web", elements: [], viewport: { zoom: 1 } };
}

// Mount with a new key for a different document/revision; never replay a snapshot
// into an existing Plait history. The owner must flush before changing that key.
export function DrawnixEditor({ initialSnapshot, dark, onDirty, onReady, ref, readOnly = false, fileActions, onZoomChange }: Props) {
  const boardRef = useRef<PlaitBoard | null>(null);
  const initial = useRef(structuredClone(initialSnapshot));
  const callbacks = useRef({ onDirty, onReady, fileActions, readOnly });
  callbacks.current = { onDirty, onReady, fileActions, readOnly };
  const host = useRef<DrawnixHost>({
    disposed: false,
    get canOpen() { return !!callbacks.current.fileActions?.open; },
    get canExport() { return !!callbacks.current.fileActions?.exportImage; },
    get readOnly() { return callbacks.current.readOnly; },
    save: async () => { await callbacks.current.fileActions?.save(); },
    open: async () => { await callbacks.current.fileActions?.open?.(); },
    exportImage: async format => { await callbacks.current.fileActions?.exportImage?.(format); },
    prepareImage: async file => (await callbacks.current.fileActions?.prepareImage(file)) ?? null,
    onError: error => callbacks.current.fileActions?.onError(error),
  });
  const configure = (board: PlaitBoard) => {
    board.options.readonly = callbacks.current.readOnly;
    installDrawnixHost(board, callbacks.current.fileActions ? host.current : undefined);
  };
  useImperativeHandle(ref, () => ({
    snapshot() {
      const board = boardRef.current;
      if (!board) throw new Error("画板尚未就绪");
      return structuredClone({
        type: "drawnix", version: 1, source: "web",
        elements: board.children, viewport: board.viewport,
      });
    },
  }), []);
  useEffect(() => {
    const board = boardRef.current;
    if (board) BoardTransforms.updateThemeColor(board, dark ? ThemeColorMode.dark : ThemeColorMode.default);
  }, [dark]);
  useEffect(() => {
    // StrictMode replays effects without recreating the board/ref. Keep that
    // local ref until React releases this component, and restore readiness.
    host.current.disposed = false;
    if (boardRef.current) { configure(boardRef.current); callbacks.current.onReady?.(true); }
    return () => {
      host.current.disposed = true;
      if (boardRef.current) disposeDrawnixResources(boardRef.current);
      callbacks.current.onReady?.(false);
    };
  }, []);
  useEffect(() => { if (boardRef.current) configure(boardRef.current); }, [readOnly, fileActions]);
  return (
    <div onKeyDownCapture={event => {
      if (!fileActions || (!event.ctrlKey && !event.metaKey)) return;
      const key = event.key.toLowerCase();
      const action = key === "s" ? () => fileActions.save() : key === "o" && fileActions.open ? () => fileActions.open?.() : key === "e" && event.shiftKey && fileActions.exportImage ? () => fileActions.exportImage?.("png") : null;
      if (!action) return;
      event.preventDefault(); event.stopPropagation();
      if (!readOnly && !host.current.disposed) void Promise.resolve().then(action).catch(fileActions.onError);
    }} inert={readOnly} className="cloud-editor cloud-editor--board" aria-label="画板编辑器">
      <Drawnix
        value={initial.current.elements}
        viewport={initial.current.viewport}
        theme={{ themeColorMode: dark ? ThemeColorMode.dark : ThemeColorMode.default }}
        afterInit={(board) => { boardRef.current = board; configure(board); callbacks.current.onReady?.(true); }}
        onValueChange={() => callbacks.current.onDirty()}
        onViewportChange={viewport => onZoomChange?.(viewport.zoom)}
      />
    </div>
  );
}
