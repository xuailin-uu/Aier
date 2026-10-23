import { Drawnix } from "@drawnix/drawnix";
import { BoardTransforms, ThemeColorMode, type PlaitBoard, type PlaitElement, type Viewport } from "@plait/core";
import { useEffect, useRef, type Ref } from "react";
import { useImperativeHandle } from "react";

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
  onDirty: () => void;
  onReady?: (ready: boolean) => void;
  ref?: Ref<DrawnixEditorHandle>;
};

export function emptyBoard(): BoardSnapshot {
  return { type: "drawnix", version: 1, source: "web", elements: [], viewport: { zoom: 1 } };
}

// Mount with a new key for a different document/revision; never replay a snapshot
// into an existing Plait history. The owner must flush before changing that key.
export function DrawnixEditor({ initialSnapshot, dark, onDirty, onReady, ref }: Props) {
  const boardRef = useRef<PlaitBoard | null>(null);
  const initial = useRef(structuredClone(initialSnapshot));
  const callbacks = useRef({ onDirty, onReady });
  callbacks.current = { onDirty, onReady };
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
    if (boardRef.current) callbacks.current.onReady?.(true);
    return () => { callbacks.current.onReady?.(false); };
  }, []);
  return (
    <div className="cloud-editor cloud-editor--board" aria-label="画板编辑器">
      <Drawnix
        value={initial.current.elements}
        viewport={initial.current.viewport}
        theme={{ themeColorMode: dark ? ThemeColorMode.dark : ThemeColorMode.default }}
        afterInit={(board) => { boardRef.current = board; callbacks.current.onReady?.(true); }}
        onValueChange={() => callbacks.current.onDirty()}
      />
    </div>
  );
}
