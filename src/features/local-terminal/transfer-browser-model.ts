import type { DirectoryEntry, DirectoryLocation, FileDrive } from "../../lib/ipc/bindings";

export type TransferSide = "local" | "remote";
export type TransferEntry = Pick<DirectoryEntry, "name" | "sizeBytes" | "isDirectory"> & {
  localRef: string;
  localPath: string;
  remotePath: string;
  upload: boolean;
};

export function transferEntry(
  source: TransferSide, entry: DirectoryEntry, destination: TransferSide, directory: DirectoryLocation,
): TransferEntry | null {
  if (source === destination || entry.isSymlink) return null;
  const upload = source === "local";
  return {
    upload,
    localPath: upload ? entry.displayPath : directory.displayPath,
    localRef: upload ? entry.entryRef : directory.directoryRef,
    remotePath: upload ? directory.directoryRef : entry.entryRef,
    name: entry.name,
    sizeBytes: entry.sizeBytes,
    isDirectory: entry.isDirectory,
  };
}

export function transferBreadcrumbs(path: string) {
  const windows = /^[A-Za-z]:[\\/]/.test(path);
  const root = windows ? path.slice(0, 3) : "/";
  const separator = windows ? /[\\/]/ : /\//;
  const crumbs = [{ label: root, path: root }];
  let end = root.length;
  for (const label of path.slice(end).split(separator)) {
    if (!label) continue;
    end = path.indexOf(label, end) + label.length;
    crumbs.push({ label, path: path.slice(0, end) });
  }
  return crumbs;
}

export function defaultTransferDrive(drives: FileDrive[]) {
  return drives.find(drive => drive.id === "downloads")
    ?? drives.find(drive => drive.kind === "profile")
    ?? drives.find(drive => drive.kind === "disk");
}

export function folderLocation(entry: DirectoryEntry): DirectoryLocation {
  return { directoryRef: entry.entryRef, displayPath: entry.displayPath };
}
