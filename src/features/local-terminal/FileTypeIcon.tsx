import { Folder, FolderOpen } from "lucide-react";
import { VscodeFileIcon } from "../../components/file-icons";

export function FileTypeIcon({ name, isDirectory }: { name: string; isDirectory: boolean }) {
  if (isDirectory) {
    const Icon = name === ".." ? FolderOpen : Folder;
    return <Icon className="file-type-icon" size={18} aria-hidden="true" />;
  }
  return <VscodeFileIcon className="file-type-icon" name={name} isDirectory={false} />;
}
