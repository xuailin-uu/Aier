type FileVisualKind =
  | "folder"
  | "typescript"
  | "javascript"
  | "json"
  | "markup"
  | "style"
  | "markdown"
  | "image"
  | "archive"
  | "shell"
  | "rust"
  | "python"
  | "config"
  | "database"
  | "document"
  | "generic";

const extensionKinds: Record<string, FileVisualKind> = {
  ts: "typescript",
  tsx: "typescript",
  js: "javascript",
  jsx: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  json: "json",
  jsonc: "json",
  html: "markup",
  htm: "markup",
  xml: "markup",
  svg: "markup",
  css: "style",
  scss: "style",
  sass: "style",
  less: "style",
  md: "markdown",
  mdx: "markdown",
  png: "image",
  jpg: "image",
  jpeg: "image",
  gif: "image",
  webp: "image",
  avif: "image",
  ico: "image",
  bmp: "image",
  zip: "archive",
  rar: "archive",
  "7z": "archive",
  tar: "archive",
  gz: "archive",
  bz2: "archive",
  xz: "archive",
  sh: "shell",
  bash: "shell",
  zsh: "shell",
  ps1: "shell",
  bat: "shell",
  cmd: "shell",
  rs: "rust",
  py: "python",
  pyw: "python",
  yaml: "config",
  yml: "config",
  toml: "config",
  ini: "config",
  conf: "config",
  config: "config",
  env: "config",
  sql: "database",
  db: "database",
  sqlite: "database",
  sqlite3: "database",
  pdf: "document",
  doc: "document",
  docx: "document",
  xls: "document",
  xlsx: "document",
  txt: "document",
};

export function fileVisualKind(name: string, isDirectory: boolean): FileVisualKind {
  if (isDirectory) return "folder";
  const lower = name.toLocaleLowerCase();
  if (/^\.(bashrc|zshrc|profile)$/.test(lower)) return "shell";
  if (/^\.(gitignore|gitattributes|gitconfig)$/.test(lower)) return "config";
  if (lower === "dockerfile" || lower === "makefile") return "config";
  const extension = lower.includes(".") ? lower.split(".").pop() ?? "" : "";
  return extensionKinds[extension] ?? "generic";
}

export function FileTypeIcon({ name, isDirectory }: { name: string; isDirectory: boolean }) {
  const kind = fileVisualKind(name, isDirectory);
  if (kind === "folder") {
    return (
      <svg className="file-type-icon file-type-icon--folder" viewBox="0 0 24 24" aria-hidden="true">
        <path d="M2.75 6.25A2.25 2.25 0 0 1 5 4h4l2 2h8A2.25 2.25 0 0 1 21.25 8.25v9.5A2.25 2.25 0 0 1 19 20H5a2.25 2.25 0 0 1-2.25-2.25z" fill="currentColor" opacity=".32" />
        <path d="M2.75 8h18.5v9.75A2.25 2.25 0 0 1 19 20H5a2.25 2.25 0 0 1-2.25-2.25z" fill="currentColor" />
      </svg>
    );
  }
  return (
    <svg className={`file-type-icon file-type-icon--${kind}`} viewBox="0 0 24 24" aria-hidden="true">
      <path d="M6 2.75h7.25L19 8.5V20a1.25 1.25 0 0 1-1.25 1.25H6A1.25 1.25 0 0 1 4.75 20V4A1.25 1.25 0 0 1 6 2.75Z" fill="currentColor" opacity=".24" />
      <path d="M13.25 2.75V7.5a1 1 0 0 0 1 1H19" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round" />
      <FileGlyph kind={kind} />
    </svg>
  );
}

function FileGlyph({ kind }: { kind: Exclude<FileVisualKind, "folder"> }) {
  switch (kind) {
    case "typescript":
      return <text x="7" y="17" fill="currentColor" fontSize="6.5" fontWeight="700">TS</text>;
    case "javascript":
      return <text x="7" y="17" fill="currentColor" fontSize="6.5" fontWeight="700">JS</text>;
    case "json":
      return <path d="M9 11.5c-1 0-1 .8-1 1.5s0 1.5-1 1.5m8-3c1 0 1 .8 1 1.5s0 1.5 1 1.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />;
    case "markup":
      return <path d="m10 11-2.5 2.5L10 16m4-5 2.5 2.5L14 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />;
    case "style":
      return <path d="M8 11h8l-.7 6-3.3 1-3.3-1z" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinejoin="round" />;
    case "markdown":
      return <path d="M7.5 17v-5l2.5 2.5 2.5-2.5v5m1.5-2.5 1.5 1.5 1.5-1.5" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />;
    case "image":
      return <path d="m7.5 17 2.8-3 2.2 2 1.8-1.8 2.2 2.8zm6.8-5.4h.01" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />;
    case "archive":
      return <path d="M10 10.5h4m-4 2.5h4m-4 2.5h4m-2-5v7" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />;
    case "shell":
      return <path d="m8 12 2.5 2L8 16m4 0h4" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />;
    case "rust":
      return <text x="7.4" y="17" fill="currentColor" fontSize="7" fontWeight="700">RS</text>;
    case "python":
      return <path d="M9 12v-1.2c0-.8.6-1.3 1.4-1.3h2.1V13h-3c-.8 0-1.5.6-1.5 1.5V16m7-1v1.2c0 .8-.6 1.3-1.4 1.3h-2.1V14h3c.8 0 1.5-.6 1.5-1.5V11" fill="none" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />;
    case "config":
      return <path d="M8 11h8m-6 3h6m-8 3h8" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />;
    case "database":
      return <path d="M8 11.5c0-1 1.8-1.7 4-1.7s4 .7 4 1.7v4.8c0 1-1.8 1.7-4 1.7s-4-.7-4-1.7zm0 0c0 1 1.8 1.7 4 1.7s4-.7 4-1.7m-8 2.4c0 1 1.8 1.7 4 1.7s4-.7 4-1.7" fill="none" stroke="currentColor" strokeWidth="1.3" />;
    case "document":
      return <path d="M8 11h8m-8 3h8m-8 3h5" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />;
    case "generic":
      return <text x="9.5" y="17" fill="currentColor" fontSize="9" fontWeight="700">?</text>;
  }
}
