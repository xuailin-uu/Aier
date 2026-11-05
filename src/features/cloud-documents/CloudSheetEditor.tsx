import { useEffect, useImperativeHandle, useMemo, useRef } from "react";
import type { IWorkbookData } from "@univerjs/presets";
import { UniverEditor, type UniverEditorHandle } from "./editors/UniverEditor";
import type { SnapshotEditorProps } from "./snapshot-editor";
import { useDocumentDarkMode } from "./use-document-theme";

export function CloudSheetEditor({ content, readOnly, disabled, onDirty, onPending, onSave, onError, onStatus, ref, interactiveReadOnly = false }: SnapshotEditorProps & { interactiveReadOnly?: boolean }) {
  const initial = useRef(content);
  const snapshot = useMemo(() => JSON.parse(initial.current) as IWorkbookData, []);
  const buffer = useRef(content);
  const editor = useRef<UniverEditorHandle>(null);
  const version = useRef(0);
  const savedVersion = useRef(0);
  const ready = useRef(false);
  const owner = useRef(true);
  const dark = useDocumentDarkMode();
  useEffect(() => { owner.current = true; return () => { owner.current = false; }; }, []);
  useImperativeHandle(ref, () => ({
    activeSheetId: () => editor.current?.activeSheetId(),
    async flush(commitEditing = true) {
      if (!ready.current || !editor.current) return buffer.current;
      if (version.current === savedVersion.current && !editor.current.hasPendingChanges()) return buffer.current;
      const capturedVersion = version.current;
      const workbook = await editor.current.flush(commitEditing);
      const serialized = JSON.stringify(workbook);
      if (new TextEncoder().encode(serialized).byteLength > 10 * 1024 * 1024) throw new Error("表格不能超过 10 MiB，请撤销部分内容后重试保存");
      buffer.current = serialized;
      savedVersion.current = capturedVersion;
      onStatus(`${workbook.sheetOrder.length} 张工作表`);
      return serialized;
    },
    hasPendingChanges: () => version.current !== savedVersion.current || (editor.current?.hasPendingChanges() ?? false),
  }), [onStatus]);
  return <div className="cloud-documents__native-editor" inert={disabled || (readOnly && !interactiveReadOnly)}>
    <UniverEditor ref={editor} initialSnapshot={snapshot} dark={dark} readOnly={readOnly}
      onReady={value => { ready.current = value; if (value && owner.current) onStatus(`${snapshot.sheetOrder.length} 张工作表`); }}
      onPending={() => { if (owner.current && !readOnly) onPending?.(); }}
      onSave={() => { void onSave().catch(onError); }}
      onDirty={() => { if (owner.current && !readOnly) { version.current += 1; onDirty(); } }} />
  </div>;
}
