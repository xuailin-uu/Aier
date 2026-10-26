/** Shared boundary for lazy native editors; IPC DTOs remain generated from Rust. */
export type SnapshotEditorHandle = {
  activeSheetId?: () => string | undefined;
  flush: (commitEditing?: boolean) => Promise<string>;
  hasPendingChanges: () => boolean;
};
export type SnapshotEditorProps = {
  content: string;
  readOnly: boolean;
  disabled: boolean;
  onDirty: () => void;
  onPending?: () => void;
  onSave: () => Promise<void>;
  onOpen?: () => Promise<void>;
  onError: (error: unknown) => void;
  onStatus: (status: string) => void;
  ref?: React.Ref<SnapshotEditorHandle>;
};
