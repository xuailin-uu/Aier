import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";
import type { CloudOpenHandoff } from "./ipc/bindings";

type Cursor = Pick<CloudOpenHandoff, "anchor" | "head" | "scrollLeft" | "scrollTop">;

// The caller has already matched the entry and content revision. Keep just
// coordinates, never a view, transaction, undo stack or document snapshot.
export function editorPosition(cursor: Cursor) {
  return ViewPlugin.fromClass(class {
    private alive = true;
    private ready = false;
    constructor(private readonly view: EditorView) {
      queueMicrotask(() => {
        if (!this.alive || this.ready) return;
        const { anchor, head } = cursor;
        if (anchor !== null && head !== null && Math.max(anchor, head) <= view.state.doc.length)
          view.dispatch({ selection: { anchor, head } });
        view.requestMeasure({
          read: () => ({ top: cursor.scrollTop ?? 0, left: cursor.scrollLeft ?? 0 }),
          write: ({ top, left }) => {
            if (!this.alive || this.ready) return;
            view.scrollDOM.scrollTop = top;
            view.scrollDOM.scrollLeft = left;
            this.ready = true;
          },
        });
      });
      view.scrollDOM.addEventListener("scroll", this.scroll);
    }
    private scroll = () => {
      if (!this.ready) return;
      cursor.scrollTop = Math.max(0, this.view.scrollDOM.scrollTop);
      cursor.scrollLeft = Math.max(0, this.view.scrollDOM.scrollLeft);
    };
    update(change: ViewUpdate) {
      if (!change.selectionSet && !change.docChanged) return;
      const { anchor, head } = change.state.selection.main;
      cursor.anchor = anchor;
      cursor.head = head;
    }
    destroy() {
      this.alive = false;
      this.view.scrollDOM.removeEventListener("scroll", this.scroll);
    }
  });
}
