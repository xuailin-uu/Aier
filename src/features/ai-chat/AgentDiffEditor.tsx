import { getChunks, getOriginalDoc, unifiedMergeView } from "@codemirror/merge";
import { ViewPlugin, type EditorView } from "@codemirror/view";
import { useMemo } from "react";

import { TextCodeEditor } from "../../components/editors/TextCodeEditor";
import type { AgentDiffText } from "../../lib/ipc/bindings";

const noop = () => {};

// Deleted widgets are outside the current document. Anchor each original number
// to its own logical row so wrapping and zoom cannot shift later numbers.
function numberDeletions(view: EditorView) {
  const chunks = getChunks(view.state)?.chunks;
  if (!chunks) return;
  const original = getOriginalDoc(view.state);
  for (const widget of view.contentDOM.querySelectorAll<HTMLElement>(".cm-deletedChunk")) {
    const from = view.posAtDOM(widget);
    let lo = 0, hi = chunks.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (chunks[mid]!.fromB < from) lo = mid + 1;
      else hi = mid;
    }
    const chunk = chunks[lo];
    if (!chunk || chunk.fromB !== from || chunk.fromA === chunk.toA) continue;
    const start = String(original.lineAt(chunk.fromA).number - 1);
    if (widget.style.getPropertyValue("--original-start") !== start) {
      widget.style.setProperty("--original-start", start);
    }
  }
}

const originalLineNumbers = ViewPlugin.define(view => {
  // The initial render precedes the first docViewUpdate.
  view.requestMeasure({ read: () => null, write: () => numberDeletions(view) });
  return { docViewUpdate: numberDeletions };
});

export default function AgentDiffEditor({ path, text }: { path: string; text: AgentDiffText }) {
  const extensions = useMemo(() => [originalLineNumbers, unifiedMergeView({
    original: text.before,
    mergeControls: false,
    collapseUnchanged: { margin: 3, minSize: 8 },
  })], [text.before]);
  return (
    <TextCodeEditor appearance="document" ariaLabel={`代码对比 ${path}`} fileName={path.split("/").at(-1) ?? path}
      readOnly showCodeAnnotations={false} initialValue={text.after} value={text.after} extensions={extensions}
      onChange={noop} onSave={noop} />
  );
}
