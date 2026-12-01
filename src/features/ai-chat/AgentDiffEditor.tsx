import { unifiedMergeView } from "@codemirror/merge";
import { useMemo } from "react";

import { TextCodeEditor } from "../../components/editors/TextCodeEditor";
import type { AgentDiffText } from "../../lib/ipc/bindings";

const noop = () => {};

export default function AgentDiffEditor({ path, text }: { path: string; text: AgentDiffText }) {
  const extensions = useMemo(() => unifiedMergeView({
    original: text.before,
    mergeControls: false,
    collapseUnchanged: { margin: 3, minSize: 8 },
  }), [text.before]);
  return (
    <TextCodeEditor ariaLabel={`代码对比 ${path}`} fileName={path.split("/").at(-1) ?? path}
      readOnly initialValue={text.after} value={text.after} extensions={extensions}
      onChange={noop} onSave={noop} />
  );
}
