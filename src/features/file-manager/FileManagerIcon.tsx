import {
  FileArchive,
  FileAudio,
  FileCode2,
  FileImage,
  FileSpreadsheet,
  FileText,
  FileVideo,
  Folder,
  type LucideIcon,
} from "lucide-react";

import type { DirectoryEntry } from "../../lib/ipc/bindings";
import { fileExtension } from "./model";

const CODE_EXTENSIONS = new Set([
  "c", "cpp", "cs", "css", "go", "h", "html", "java", "js", "json", "jsx", "md",
  "py", "rs", "scss", "sh", "sql", "toml", "ts", "tsx", "xml", "yaml", "yml",
]);
const IMAGE_EXTENSIONS = new Set(["bmp", "gif", "ico", "jpeg", "jpg", "png", "svg", "webp"]);
const AUDIO_EXTENSIONS = new Set(["flac", "m4a", "mp3", "oga", "ogg", "wav"]);
const VIDEO_EXTENSIONS = new Set(["m4v", "mov", "mp4", "webm"]);
const ARCHIVE_EXTENSIONS = new Set(["7z", "bz2", "gz", "rar", "tar", "xz", "zip"]);
const TABLE_EXTENSIONS = new Set(["csv", "ods", "xls", "xlsx"]);

type IconDescriptor = {
  icon: LucideIcon;
  kind: "archive" | "audio" | "code" | "default" | "folder" | "image" | "table" | "video";
};

type IconEntry = Pick<DirectoryEntry, "isDirectory" | "name">;

function iconDescriptor(entry: IconEntry): IconDescriptor {
  if (entry.isDirectory) return { icon: Folder, kind: "folder" };
  const extension = fileExtension(entry.name);
  if (CODE_EXTENSIONS.has(extension)) return { icon: FileCode2, kind: "code" };
  if (IMAGE_EXTENSIONS.has(extension)) return { icon: FileImage, kind: "image" };
  if (AUDIO_EXTENSIONS.has(extension)) return { icon: FileAudio, kind: "audio" };
  if (VIDEO_EXTENSIONS.has(extension)) return { icon: FileVideo, kind: "video" };
  if (ARCHIVE_EXTENSIONS.has(extension)) return { icon: FileArchive, kind: "archive" };
  if (TABLE_EXTENSIONS.has(extension)) return { icon: FileSpreadsheet, kind: "table" };
  return { icon: FileText, kind: "default" };
}

export function FileManagerIcon({ entry, size = 18 }: { entry: IconEntry; size?: number }) {
  const descriptor = iconDescriptor(entry);
  const Icon = descriptor.icon;
  return (
    <span className="file-manager-icon" data-kind={descriptor.kind} aria-hidden="true">
      <Icon size={size} strokeWidth={1.7} />
    </span>
  );
}
