import { VscodeFileIcon } from "../../components/file-icons";

export function FileTypeIcon({ name, isDirectory }: { name: string; isDirectory: boolean }) {
  return <VscodeFileIcon className="file-type-icon" name={name} isDirectory={isDirectory} />;
}
