import { useEffect, useImperativeHandle, useRef, useState } from "react";
import { CloudSheetEditor } from "./CloudSheetEditor";
import { CsvDocumentSession } from "./csv-session";
import { cloudErrorMessage } from "./ipc";
import type { SnapshotEditorHandle, SnapshotEditorProps } from "./snapshot-editor";
import { convertSpreadsheet } from "./spreadsheet-transfer";

/** Reuses the existing Univer editor; the adapter serializes edits back to CSV. */
export function CloudCsvEditor({ name, binary, content, ref, interactiveReadOnly, ...props }: SnapshotEditorProps & { name: string; binary: boolean; interactiveReadOnly?: boolean }) {
  const [source] = useState(() => ({ name, binary, content }));
  const [session] = useState(() => /\.csv$/i.test(name) ? new CsvDocumentSession(content, name, binary) : null);
  const [snapshot, setSnapshot] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const editor = useRef<SnapshotEditorHandle>(null);
  const owner = useRef<AbortController | null>(null);
  const callbacks = useRef(props);
  callbacks.current = props;
  useEffect(() => {
    const controller = new AbortController();
    owner.current = controller;
    const load = session ? session.load(controller.signal) : convertSpreadsheet({ type: "import", name: source.name, bytes: source.binary ? Uint8Array.from(atob(source.content), character => character.charCodeAt(0)) : new TextEncoder().encode(source.content) }, controller.signal).then(result => {
      if (result.type !== "import") throw new Error("表格解析结果无效");
      return result.content;
    });
    void load.then(snapshot => {
      if (!controller.signal.aborted) setSnapshot(snapshot);
    }).catch(error => {
      if (!controller.signal.aborted) { setError(cloudErrorMessage(error)); callbacks.current.onError(error); }
    });
    return () => { controller.abort(); if (owner.current === controller) owner.current = null; };
  }, [session, source]);
  useImperativeHandle(ref, () => ({
    activeSheetId: () => editor.current?.activeSheetId?.(),
    hasPendingChanges: () => session?.hasPendingChanges(editor.current) ?? false,
    flush: commitEditing => owner.current && session ? session.flush(editor.current, owner.current.signal, commitEditing) : Promise.resolve(content),
  }), [session, content]);
  if (error) return <p role="alert">表格解析失败：{error}</p>;
  if (snapshot === null) return <p role="status">正在解析表格…</p>;
  return <CloudSheetEditor {...props} ref={editor} content={snapshot} readOnly={props.readOnly || !session} interactiveReadOnly={interactiveReadOnly ?? !session} />;
}
