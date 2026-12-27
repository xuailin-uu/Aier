import type { CloudDocument, CloudHandoff, CloudOpenHandoff } from "../../lib/ipc/bindings";

export function emptyCloudPosition(): CloudHandoff {
  return {
    homeFilter: "all", homeScroll: 0, libraryId: null, location: [], expanded: [], selectedFolderId: null,
    revealId: null, search: "", trash: false, pinnedOnly: false, pinnedExpanded: true, libraryExpanded: true,
    document: null, pinnedScroll: 0, treeScroll: 0,
  };
}

// A cursor belongs to a specific revision and read/write mode. Restoring a
// newly available or remotely edited revision starts with fresh coordinates.
export function cloudCursor(previous: CloudOpenHandoff | null, current: CloudDocument): CloudOpenHandoff {
  const { id, revision } = current.meta;
  const { waitingForSync } = current;
  if (previous?.id === id && previous.revision === revision && previous.waitingForSync === waitingForSync)
    return previous;
  return { id, revision, waitingForSync, anchor: null, head: null, scrollTop: 0, scrollLeft: 0 };
}

export function sessionNeedsEditor(
  current: CloudDocument | undefined, interacted: boolean, unsupported: boolean,
  history: { canUndo: boolean; canRedo: boolean }, composing: boolean, searching: boolean,
) {
  return !!current && (composing || searching || history.canUndo || history.canRedo || (interacted && unsupported));
}
