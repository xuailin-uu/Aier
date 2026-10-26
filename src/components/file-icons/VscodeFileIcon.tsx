import excelPng from "./assets/excel.png";
import wordPng from "./assets/word.png";
import powerpointPng from "./assets/powerpoint.png";
import { Icon, type IconifyIcon } from "@iconify/react/offline";
import type { CSSProperties } from "react";
import defaultFile from "@iconify/icons-vscode-icons/default-file";
import defaultFolder from "@iconify/icons-vscode-icons/default-folder";
import fileTypeAstro from "@iconify/icons-vscode-icons/file-type-astro";
import fileTypeAudio from "@iconify/icons-vscode-icons/file-type-audio";
import fileTypeBat from "@iconify/icons-vscode-icons/file-type-bat";
import fileTypeBinary from "@iconify/icons-vscode-icons/file-type-binary";
import fileTypeBun from "@iconify/icons-vscode-icons/file-type-bun";
import fileTypeC from "@iconify/icons-vscode-icons/file-type-c";
import fileTypeCargo from "@iconify/icons-vscode-icons/file-type-cargo";
import fileTypeCHeader from "@iconify/icons-vscode-icons/file-type-cheader";
import fileTypeCpp from "@iconify/icons-vscode-icons/file-type-cpp";
import fileTypeCSharp from "@iconify/icons-vscode-icons/file-type-csharp";
import fileTypeCss from "@iconify/icons-vscode-icons/file-type-css";
import fileTypeDocker from "@iconify/icons-vscode-icons/file-type-docker";
import fileTypeDotenv from "@iconify/icons-vscode-icons/file-type-dotenv";
import fileTypeEslint from "@iconify/icons-vscode-icons/file-type-eslint";
import fileTypeExcel from "@iconify/icons-vscode-icons/file-type-excel";
import fileTypeGit from "@iconify/icons-vscode-icons/file-type-git";
import fileTypeGo from "@iconify/icons-vscode-icons/file-type-go";
import fileTypeGradle from "@iconify/icons-vscode-icons/file-type-gradle";
import fileTypeHtml from "@iconify/icons-vscode-icons/file-type-html";
import fileTypeImage from "@iconify/icons-vscode-icons/file-type-image";
import fileTypeIni from "@iconify/icons-vscode-icons/file-type-ini";
import fileTypeJava from "@iconify/icons-vscode-icons/file-type-java";
import fileTypeJsOfficial from "@iconify/icons-vscode-icons/file-type-js-official";
import fileTypeJsonOfficial from "@iconify/icons-vscode-icons/file-type-json-official";
import fileTypeKotlin from "@iconify/icons-vscode-icons/file-type-kotlin";
import fileTypeLess from "@iconify/icons-vscode-icons/file-type-less";
import fileTypeLicense from "@iconify/icons-vscode-icons/file-type-license";
import fileTypeLog from "@iconify/icons-vscode-icons/file-type-log";
import fileTypeLua from "@iconify/icons-vscode-icons/file-type-lua";
import fileTypeMakefile from "@iconify/icons-vscode-icons/file-type-makefile";
import fileTypeMarkdown from "@iconify/icons-vscode-icons/file-type-markdown";
import fileTypeMaven from "@iconify/icons-vscode-icons/file-type-maven";
import fileTypeMdx from "@iconify/icons-vscode-icons/file-type-mdx";
import fileTypeNpm from "@iconify/icons-vscode-icons/file-type-npm";
import fileTypePdf from "@iconify/icons-vscode-icons/file-type-pdf2";
import fileTypePhp from "@iconify/icons-vscode-icons/file-type-php";
import fileTypePip from "@iconify/icons-vscode-icons/file-type-pip";
import fileTypePnpm from "@iconify/icons-vscode-icons/file-type-pnpm";
import fileTypePowershell from "@iconify/icons-vscode-icons/file-type-powershell";
import fileTypePrettier from "@iconify/icons-vscode-icons/file-type-prettier";
import fileTypePython from "@iconify/icons-vscode-icons/file-type-python";
import fileTypeReactJs from "@iconify/icons-vscode-icons/file-type-reactjs";
import fileTypeReactTs from "@iconify/icons-vscode-icons/file-type-reactts";
import fileTypeRuby from "@iconify/icons-vscode-icons/file-type-ruby";
import fileTypeRust from "@iconify/icons-vscode-icons/file-type-rust";
import fileTypeSass from "@iconify/icons-vscode-icons/file-type-sass";
import fileTypeScss from "@iconify/icons-vscode-icons/file-type-scss";
import fileTypeShell from "@iconify/icons-vscode-icons/file-type-shell";
import fileTypeSql from "@iconify/icons-vscode-icons/file-type-sql";
import fileTypeSqlite from "@iconify/icons-vscode-icons/file-type-sqlite";
import fileTypeSvelte from "@iconify/icons-vscode-icons/file-type-svelte";
import fileTypeSvg from "@iconify/icons-vscode-icons/file-type-svg";
import fileTypeSwift from "@iconify/icons-vscode-icons/file-type-swift";
import fileTypeText from "@iconify/icons-vscode-icons/file-type-text";
import fileTypeToml from "@iconify/icons-vscode-icons/file-type-toml";
import fileTypeTsConfig from "@iconify/icons-vscode-icons/file-type-tsconfig";
import fileTypeTypeScript from "@iconify/icons-vscode-icons/file-type-typescript-official";
import fileTypeTypeScriptDef from "@iconify/icons-vscode-icons/file-type-typescriptdef-official";
import fileTypeVideo from "@iconify/icons-vscode-icons/file-type-video";
import fileTypeVite from "@iconify/icons-vscode-icons/file-type-vite";
import fileTypeVue from "@iconify/icons-vscode-icons/file-type-vue";
import fileTypeWord from "@iconify/icons-vscode-icons/file-type-word";
import fileTypeXml from "@iconify/icons-vscode-icons/file-type-xml";
import fileTypeYaml from "@iconify/icons-vscode-icons/file-type-yaml";
import fileTypeYarn from "@iconify/icons-vscode-icons/file-type-yarn";
import fileTypeZip from "@iconify/icons-vscode-icons/file-type-zip";
import folderTypeApi from "@iconify/icons-vscode-icons/folder-type-api";
import folderTypeComponent from "@iconify/icons-vscode-icons/folder-type-component";
import folderTypeConfig from "@iconify/icons-vscode-icons/folder-type-config";
import folderTypeController from "@iconify/icons-vscode-icons/folder-type-controller";
import folderTypeDist from "@iconify/icons-vscode-icons/folder-type-dist";
import folderTypeDocs from "@iconify/icons-vscode-icons/folder-type-docs";
import folderTypeGit from "@iconify/icons-vscode-icons/folder-type-git";
import folderTypeImages from "@iconify/icons-vscode-icons/folder-type-images";
import folderTypeNode from "@iconify/icons-vscode-icons/folder-type-node";
import folderTypePublic from "@iconify/icons-vscode-icons/folder-type-public";
import folderTypeScript from "@iconify/icons-vscode-icons/folder-type-script";
import folderTypeSrc from "@iconify/icons-vscode-icons/folder-type-src";
import folderTypeTest from "@iconify/icons-vscode-icons/folder-type-test";
import { clsx } from "clsx";

const VSCODE_ICONS = {
  file: defaultFile,
  folder: defaultFolder,
  "folder-api": folderTypeApi,
  "folder-component": folderTypeComponent,
  "folder-config": folderTypeConfig,
  "folder-controller": folderTypeController,
  "folder-dist": folderTypeDist,
  "folder-docs": folderTypeDocs,
  "folder-git": folderTypeGit,
  "folder-images": folderTypeImages,
  "folder-node": folderTypeNode,
  "folder-public": folderTypePublic,
  "folder-script": folderTypeScript,
  "folder-src": folderTypeSrc,
  "folder-test": folderTypeTest,
  astro: fileTypeAstro,
  audio: fileTypeAudio,
  bat: fileTypeBat,
  binary: fileTypeBinary,
  bun: fileTypeBun,
  c: fileTypeC,
  cargo: fileTypeCargo,
  "c-header": fileTypeCHeader,
  cpp: fileTypeCpp,
  "c-sharp": fileTypeCSharp,
  css: fileTypeCss,
  docker: fileTypeDocker,
  dotenv: fileTypeDotenv,
  eslint: fileTypeEslint,
  excel: fileTypeExcel,
  git: fileTypeGit,
  go: fileTypeGo,
  gradle: fileTypeGradle,
  html: fileTypeHtml,
  image: fileTypeImage,
  ini: fileTypeIni,
  java: fileTypeJava,
  javascript: fileTypeJsOfficial,
  json: fileTypeJsonOfficial,
  kotlin: fileTypeKotlin,
  less: fileTypeLess,
  license: fileTypeLicense,
  log: fileTypeLog,
  lua: fileTypeLua,
  makefile: fileTypeMakefile,
  markdown: fileTypeMarkdown,
  maven: fileTypeMaven,
  mdx: fileTypeMdx,
  npm: fileTypeNpm,
  pdf: fileTypePdf,
  php: fileTypePhp,
  pip: fileTypePip,
  pnpm: fileTypePnpm,
  powershell: fileTypePowershell,
  prettier: fileTypePrettier,
  python: fileTypePython,
  "react-js": fileTypeReactJs,
  "react-ts": fileTypeReactTs,
  ruby: fileTypeRuby,
  rust: fileTypeRust,
  sass: fileTypeSass,
  scss: fileTypeScss,
  shell: fileTypeShell,
  sql: fileTypeSql,
  sqlite: fileTypeSqlite,
  svelte: fileTypeSvelte,
  svg: fileTypeSvg,
  swift: fileTypeSwift,
  text: fileTypeText,
  toml: fileTypeToml,
  tsconfig: fileTypeTsConfig,
  typescript: fileTypeTypeScript,
  "typescript-def": fileTypeTypeScriptDef,
  video: fileTypeVideo,
  vite: fileTypeVite,
  vue: fileTypeVue,
  word: fileTypeWord,
  xml: fileTypeXml,
  yaml: fileTypeYaml,
  yarn: fileTypeYarn,
  zip: fileTypeZip,
} satisfies Record<string, IconifyIcon>;

export type VscodeFileIconKey = keyof typeof VSCODE_ICONS;

function unwrapIconifyData(icon: IconifyIcon): IconifyIcon {
  if (typeof icon.body === "string") return icon;

  // @iconify/icons-vscode-icons publishes CommonJS modules with a default export.
  // Vite can expose that value as either the icon data itself or `{ default: data }`.
  const wrappedIcon = icon as IconifyIcon & { default?: IconifyIcon };
  return wrappedIcon.default ?? icon;
}

const FOLDER_ICONS: Record<string, VscodeFileIconKey> = {
  ".git": "folder-git",
  ".vscode": "folder-config",
  api: "folder-api",
  apis: "folder-api",
  build: "folder-dist",
  component: "folder-component",
  components: "folder-component",
  config: "folder-config",
  configs: "folder-config",
  controller: "folder-controller",
  controllers: "folder-controller",
  dist: "folder-dist",
  doc: "folder-docs",
  docs: "folder-docs",
  image: "folder-images",
  images: "folder-images",
  img: "folder-images",
  node_modules: "folder-node",
  out: "folder-dist",
  public: "folder-public",
  script: "folder-script",
  scripts: "folder-script",
  src: "folder-src",
  static: "folder-public",
  target: "folder-dist",
  test: "folder-test",
  tests: "folder-test",
  __tests__: "folder-test",
};

const EXTENSION_ICONS: Record<string, VscodeFileIconKey> = {
  "7z": "zip",
  aac: "audio",
  aiff: "audio",
  avif: "image",
  avi: "video",
  bash: "shell",
  bat: "bat",
  bin: "binary",
  bmp: "image",
  bz2: "zip",
  c: "c",
  cjs: "javascript",
  cmd: "bat",
  conf: "ini",
  config: "ini",
  cpp: "cpp",
  cs: "c-sharp",
  css: "css",
  csv: "excel",
  cts: "typescript",
  db: "sqlite",
  dll: "binary",
  doc: "word",
  docx: "word",
  exe: "binary",
  env: "dotenv",
  fish: "shell",
  flac: "audio",
  gif: "image",
  go: "go",
  gz: "zip",
  gradle: "gradle",
  h: "c-header",
  hpp: "c-header",
  htm: "html",
  html: "html",
  ico: "image",
  ini: "ini",
  java: "java",
  jpeg: "image",
  jpg: "image",
  js: "javascript",
  json: "json",
  json5: "json",
  jsonc: "json",
  jsx: "react-js",
  kt: "kotlin",
  kts: "kotlin",
  less: "less",
  log: "log",
  lua: "lua",
  m4a: "audio",
  m4v: "video",
  md: "markdown",
  mdx: "mdx",
  mjs: "javascript",
  mkv: "video",
  mov: "video",
  mp3: "audio",
  mp4: "video",
  mts: "typescript",
  ogg: "audio",
  oga: "audio",
  ods: "excel",
  pdf: "pdf",
  php: "php",
  png: "image",
  ps1: "powershell",
  psd1: "powershell",
  psm1: "powershell",
  py: "python",
  pyw: "python",
  rar: "zip",
  rb: "ruby",
  rs: "rust",
  sass: "sass",
  scss: "scss",
  sh: "shell",
  sql: "sql",
  sqlite: "sqlite",
  sqlite3: "sqlite",
  svelte: "svelte",
  svg: "svg",
  swift: "swift",
  tar: "zip",
  toml: "toml",
  ts: "typescript",
  tsx: "react-ts",
  txt: "text",
  vue: "vue",
  wav: "audio",
  webm: "video",
  webp: "image",
  xls: "excel",
  xlsx: "excel",
  xml: "xml",
  xz: "zip",
  yaml: "yaml",
  yml: "yaml",
  zip: "zip",
  zsh: "shell",
};

const EXACT_FILE_ICONS: Record<string, VscodeFileIconKey> = {
  ".bash_profile": "shell",
  ".bashrc": "shell",
  ".gitattributes": "git",
  ".gitconfig": "git",
  ".gitignore": "git",
  ".gitmodules": "git",
  ".npmignore": "npm",
  ".npmrc": "npm",
  ".profile": "shell",
  ".zshrc": "shell",
  "bun.lock": "bun",
  "bun.lockb": "bun",
  "bunfig.toml": "bun",
  "cargo.lock": "cargo",
  "cargo.toml": "cargo",
  "go.mod": "go",
  "go.sum": "go",
  "npm-shrinkwrap.json": "npm",
  "package-lock.json": "npm",
  "package.json": "npm",
  "pipfile": "pip",
  "pnpm-lock.yaml": "pnpm",
  "pnpm-workspace.yaml": "pnpm",
  "pom.xml": "maven",
  "pyproject.toml": "pip",
  "requirements.txt": "pip",
  "yarn.lock": "yarn",
};

export function resolveVscodeFileIconKey(name: string, isDirectory: boolean): VscodeFileIconKey {
  const lowerName = name.toLocaleLowerCase();
  if (isDirectory) return FOLDER_ICONS[lowerName] ?? "folder";

  const exactIcon = EXACT_FILE_ICONS[lowerName];
  if (exactIcon) return exactIcon;
  if (lowerName === "makefile" || lowerName.startsWith("makefile.")) return "makefile";
  if (
    lowerName === "dockerfile"
    || lowerName.startsWith("dockerfile.")
    || lowerName.startsWith("docker-compose.")
  ) return "docker";
  if (lowerName === "tsconfig.json" || /^tsconfig\..+\.json$/.test(lowerName)) return "tsconfig";
  if (/^vite\.config\.[^.]+$/.test(lowerName)) return "vite";
  if (lowerName === ".env" || lowerName.startsWith(".env.")) return "dotenv";
  if (lowerName.startsWith("eslint.config.") || lowerName.startsWith(".eslintrc")) return "eslint";
  if (lowerName.startsWith("prettier.config.") || lowerName.startsWith(".prettierrc")) return "prettier";
  if (/^(license|copying)(\..+)?$/.test(lowerName)) return "license";
  if (/^(readme|changelog)(\..+)?$/.test(lowerName)) return "markdown";
  if (
    lowerName.endsWith(".d.ts")
    || lowerName.endsWith(".d.mts")
    || lowerName.endsWith(".d.cts")
  ) return "typescript-def";

  const extensionIndex = lowerName.lastIndexOf(".");
  const extension = extensionIndex > 0 ? lowerName.slice(extensionIndex + 1) : "";
  return EXTENSION_ICONS[extension] ?? "file";
}

export function VscodeFileIcon({
  name,
  isDirectory,
  size = 18,
  className,
}: {
  name: string;
  isDirectory: boolean;
  size?: number;
  className?: string;
}) {
  const officeType = !isDirectory ? /\.(?:xlsx?|csv|univer\.json)$/i.test(name) ? "excel" : /\.(?:docx?|docs|univer-docs\.json)$/i.test(name) ? "word" : /\.(?:pptx?|univer-slides\.json)$/i.test(name) ? "powerpoint" : null : null;
  if (officeType) return <img src={{ excel: excelPng, word: wordPng, powerpoint: powerpointPng }[officeType]} width={size} height={size} className={clsx("vscode-file-icon", className)} data-office-icon={officeType} style={{ width: size, height: size }} alt="" aria-hidden="true" draggable={false} />;
  const iconKey = resolveVscodeFileIconKey(name, isDirectory);
  const icon = unwrapIconifyData(VSCODE_ICONS[iconKey]);
  const style = { width: size, height: size } satisfies CSSProperties;
  return (
    <span
      className={clsx("vscode-file-icon", className)}
      data-vscode-icon={iconKey}
      style={style}
      aria-hidden="true"
    >
      <Icon icon={icon} width="100%" height="100%" focusable={false} />
    </span>
  );
}
