import type { KnowledgeDocument } from "../../lib/ipc/bindings";

export const documentStatuses = { uploaded: "已上传", waiting: "等待中", processing: "处理中", completed: "已完成", failed: "失败", cancelled: "已取消" } as const;
export const documentStages: Record<string, string> = { uploaded: "已上传", parsing: "解析中", chunking: "分块中", embedding: "向量化中", completed: "已完成", cancelled: "已取消" };
export const documentPageSizes = [10, 20, 50] as const;
export const maxUploadFiles = 256;
export const maxDocumentBytes = 32 * 1024 * 1024;
export type PendingDocument = { id: string; file: File; path: string; type: string; previous?: KnowledgeDocument };
export type DocumentFilters = { search: string; tag: string; type: string; status: string; start: string; end: string };
export const emptyDocumentFilters: DocumentFilters = { search: "", tag: "all", type: "all", status: "all", start: "", end: "" };

const codeExtensions = new Set([
  "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "py", "pyw", "rs", "go", "java", "kt", "kts", "scala",
  "c", "h", "cc", "cpp", "cxx", "hh", "hpp", "hxx", "cs", "swift", "m", "mm", "rb", "php", "lua", "pl", "r",
  "dart", "sh", "bash", "zsh", "fish", "ps1", "bat", "cmd", "sql", "css", "scss", "sass", "less", "vue", "svelte",
  "groovy", "gradle", "ex", "exs", "erl", "hrl", "hs", "clj", "fs", "fsx", "vb", "zig", "sol", "asm", "proto", "graphql",
]);
export const uploadDocumentExtensions = ["doc", "xlsx", "xls", "jsonl", "docx", "pptx", "pdf", "html", "htm", "txt", "md", "csv", "json", "xml", "png", "jpg", "jpeg", "webp", ...codeExtensions] as const;
export const documentUploadAccept = uploadDocumentExtensions.map((extension) => `.${extension}`).join(",");
export function documentExtension(path: string) { return path.split(".").at(-1)?.toLowerCase() ?? ""; }
export function documentProcessingProgress(documents: readonly KnowledgeDocument[]) {
  const counts = { uploaded: 0, waiting: 0, processing: 0, completed: 0, failed: 0, cancelled: 0 };
  for (const doc of documents) counts[doc.status]++;
  const total = documents.length - counts.uploaded;
  const ended = counts.completed + counts.failed + counts.cancelled;
  return { ...counts, total, ended, percent: total ? Math.round(ended / total * 100) : 0 };
}

export function documentType(path: string) {
  const extension = documentExtension(path);
  if (codeExtensions.has(extension)) return "code";
  return ["png", "jpg", "jpeg", "webp"].includes(extension) ? "image" : extension;
}
export function formatDocumentSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}
export function filterDocuments(documents: readonly KnowledgeDocument[], filters: DocumentFilters) {
  const search = filters.search.trim().toLocaleLowerCase();
  return documents.filter((doc) => (!search || doc.name.toLocaleLowerCase().includes(search))
    && (filters.tag === "all" || doc.tags.includes(filters.tag.startsWith("tag:") ? filters.tag.slice(4) : filters.tag))
    && (filters.type === "all" || documentExtension(doc.name) === filters.type)
    && (filters.status === "all" || doc.status === filters.status)
    && (!filters.start || new Date(doc.updatedAt).getTime() >= new Date(`${filters.start}T00:00:00`).getTime())
    && (!filters.end || new Date(doc.updatedAt).getTime() <= new Date(`${filters.end}T23:59:59.999`).getTime()));
}
export function folderContents(documents: readonly KnowledgeDocument[], path: string) {
  const prefix = path ? `${path}/` : "";
  const folders = new Set<string>();
  const files: KnowledgeDocument[] = [];
  for (const doc of documents) {
    if (!doc.relativePath.startsWith(prefix)) continue;
    const rest = doc.relativePath.slice(prefix.length);
    if (rest.includes("/")) folders.add(`${prefix}${rest.split("/")[0]}`);
    else files.push(doc);
  }
  return { folders: [...folders].sort((a, b) => a.localeCompare(b)), files };
}
export function prepareRevision(file: File, previous: KnowledgeDocument): PendingDocument {
  const [entry] = prepareDocuments([file]);
  if (!entry || previous.status !== "completed" || documentExtension(file.name) !== documentExtension(previous.relativePath)) {
    throw new Error("请为已处理完成的文档选择相同格式的新版本");
  }
  return { ...entry, previous, id: previous.id, path: previous.relativePath };
}

export function prepareDocuments(files: FileList | readonly File[], folder = ""): PendingDocument[] {
  if (files.length > maxUploadFiles) throw new Error(`每次最多选择 ${maxUploadFiles} 个文件`);
  const paths = new Set<string>();
  return Array.from(files).map((file) => {
    const relativePath = file.webkitRelativePath || file.name;
    const path = folder ? `${folder}/${relativePath}` : relativePath;
    const type = documentType(path);
    if (!uploadDocumentExtensions.some((extension) => extension === documentExtension(path))) throw new Error(`不支持的文件类型：${path}`);
    if (!file.size || file.size > maxDocumentBytes) throw new Error(`文件需非空且不超过 32 MiB：${path}`);
    if (paths.has(path)) throw new Error(`存在重复文件路径：${path}`);
    paths.add(path);
    return { id: crypto.randomUUID(), file, path, type };
  });
}

// Build just the opened directory level; avoid materializing a deep tree for every document.
export function documentFolderEntries(documents: readonly KnowledgeDocument[], parent: string) {
  const prefix=parent ? `${parent}/` : "";
  const entries=new Map<string,{name:string;path:string;hasChildren:boolean}>();
  for(const doc of documents) {
    if(!doc.relativePath.startsWith(prefix))continue;
    const parts=doc.relativePath.slice(prefix.length).split("/");
    if(parts.length<2)continue;
    const name=parts[0]!;const previous=entries.get(name);
    entries.set(name,{name,path:`${prefix}${name}`,hasChildren:Boolean(previous?.hasChildren)||parts.length>2});
  }
  return [...entries.values()].sort((a,b)=>a.name.localeCompare(b.name));
}
