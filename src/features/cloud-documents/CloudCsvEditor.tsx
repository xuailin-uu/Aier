import { useEffect, useImperativeHandle, useRef, useState } from "react";
import { CloudSheetEditor } from "./CloudSheetEditor";
import { CsvDocumentSession } from "./csv-session";
import { cloudErrorMessage } from "./ipc";
import type { SnapshotEditorHandle, SnapshotEditorProps } from "./snapshot-editor";

/** Reuses the existing Univer editor; the adapter serializes edits back to CSV. */
export function CloudCsvEditor({ name, binary, content, ref, ...props }: SnapshotEditorProps & { name: string; binary: boolean }) {
  const [session] = useState(() => new CsvDocumentSession(content, name, binary));
  const [snapshot, setSnapshot] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const editor = useRef<SnapshotEditorHandle>(null);
  const owner = useRef<AbortController | null>(null);
  const callbacks = useRef(props);
  callbacks.current = props;
  useEffect(() => {
    const controller = new AbortController();
    owner.current = controller;
    void session.load(controller.signal).then(snapshot => {
      if (!controller.signal.aborted) setSnapshot(snapshot);
    }).catch(error => {
      if (!controller.signal.aborted) { setError(cloudErrorMessage(error)); callbacks.current.onError(error); }
    });
    return () => { controller.abort(); if (owner.current === controller) owner.current = null; };
  }, [session]);
  useImperativeHandle(ref, () => ({
    activeSheetId: () => editor.current?.activeSheetId?.(),
    hasPendingChanges: () => session.hasPendingChanges(editor.current),
    flush: commitEditing => owner.current ? session.flush(editor.current, owner.current.signal, commitEditing) : Promise.resolve(content),
  }), [session, content]);
  if (error) return <p role="alert">CSV 解析失败：{error}</p>;
  if (snapshot === null) return <p role="status">正在解析 CSV 表格…</p>;
  return <CloudSheetEditor {...props} ref={editor} content={snapshot} />;
}
