import { VscodeFileIcon } from "../../components/file-icons";
import type { DirectoryEntry } from "../../lib/ipc/bindings";

type IconEntry = Pick<DirectoryEntry, "isDirectory" | "name">;

export function FileManagerIcon({ entry, size = 18 }: { entry: IconEntry; size?: number }) {
  return (
    <VscodeFileIcon
      className="file-manager-icon"
      name={entry.name}
      isDirectory={entry.isDirectory}
      size={size}
    />
  );
}
