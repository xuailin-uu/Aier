import { commands, type AiProjectFileEntry, type TeamFile, type TeamFileAction, type TeamRoom } from "../../../lib/ipc/bindings";
import { AppCommandError, commandData } from "../../local-terminal/ipc";
import { fileBase64 } from "../prepare-chat-files";

type FileScope = Pick<TeamRoom, "id" | "generation">;
const transferType = "application/x-team-file";
const reference = "Aier://team-files/";
const pageBytes = 256 * 1024;

export function teamFileBelongsTo(room: FileScope & Pick<TeamRoom, "projectId">, file: TeamFile) {
  return room.id === file.roomId && room.generation === file.generation && room.projectId === file.projectId;
}

function assertFileScope(room: FileScope & Pick<TeamRoom, "projectId">, file: TeamFile) {
  if (!teamFileBelongsTo(room, file)) {
    throw new Error("此文件不属于当前群组或项目");
  }
}

export function teamFileRequest(room: FileScope, action: TeamFileAction) {
  return commandData(commands.aiTeamFile({ roomId: room.id, generation: room.generation, action }));
}

export async function uploadTeamFile(
  room: TeamRoom, file: File, signal: AbortSignal, onProgress: (ratio: number) => void,
): Promise<TeamFile> {
  signal.throwIfAborted();
  const handle = await teamFileRequest(room, {
    kind: "begin", relativePath: file.webkitRelativePath || file.name, size: file.size,
  });
  if (handle.kind !== "upload") throw new Error("未取得群文件上传凭据");
  const { uploadId } = handle;
  let cleanup: Promise<unknown> | undefined;
  const cancel = () => {
    cleanup ??= teamFileRequest(room, { kind: "cancel", uploadId });
    return cleanup;
  };
  const abort = () => { void cancel().catch(() => {}); };
  signal.addEventListener("abort", abort, { once: true });
  try {
    signal.throwIfAborted();
    if (handle.offset !== 0) throw new Error("上传凭据的起始位置不正确，请重新选择文件");
    let offset = handle.offset;
    while (offset < file.size) {
      signal.throwIfAborted();
      const end = Math.min(file.size, offset + pageBytes);
      const dataBase64 = await fileBase64(new File([file.slice(offset, end)], file.name));
      signal.throwIfAborted();
      const receipt = await teamFileRequest(room, { kind: "append", uploadId, offset, dataBase64 });
      signal.throwIfAborted();
      if (receipt.kind !== "upload" || receipt.uploadId !== uploadId || receipt.offset !== end) {
        throw new Error("群文件写入进度不一致，请重新选择文件");
      }
      offset = end;
      if (offset < file.size) onProgress(offset / file.size);
    }
    signal.throwIfAborted();
    const result = await teamFileRequest(room, { kind: "finish", uploadId });
    signal.throwIfAborted();
    if (result.kind !== "file") throw new Error("群文件未完成导入");
    assertFileScope(room, result.file);
    if (result.file.source !== "upload" || result.file.size !== file.size) throw new Error("群文件版本不一致");
    onProgress(1);
    return result.file;
  } catch (error) {
    await cancel().catch(() => {});
    throw error;
  } finally {
    signal.removeEventListener("abort", abort);
  }
}

export function startTeamFileDrag(transfer: Pick<DataTransfer, "effectAllowed" | "setData">, file: TeamFile) {
  transfer.effectAllowed = "copy";
  transfer.setData(transferType, file.id);
  transfer.setData("text/plain", reference + file.id);
}

export function teamFileId(transfer: Pick<DataTransfer, "getData">): string | null {
  const custom = transfer.getData(transferType);
  const plain = transfer.getData("text/plain").trim();
  const id = custom || (plain.startsWith(reference) ? plain.slice(reference.length) : "");
  return /^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/iu.test(id) ? id : null;
}

export async function checkTeamFile(room: TeamRoom, file: TeamFile) {
  assertFileScope(room, file);
  const result = await teamFileRequest(room, { kind: "read", fileId: file.id, offset: file.size });
  if (result.kind !== "bytes" || !result.done || result.nextOffset !== file.size) {
    throw new Error("群文件版本已失效");
  }
}

export async function teamFileText(room: TeamRoom, file: TeamFile, signal?: AbortSignal): Promise<string> {
  assertFileScope(room, file);
  if (file.preview !== "text") throw new Error("无法读取正文，请下载原件");
  signal?.throwIfAborted();
  // 宿主仅返回完整解析的正文，保留 Markdown 原文，避免从渲染后的节点取值。
  const result = await teamFileRequest(room, { kind: "preview", fileId: file.id });
  signal?.throwIfAborted();
  if (result.kind !== "preview" || result.text === null) {
    throw new Error((result.kind === "preview" && result.reason) || "无法读取正文，请下载原件");
  }
  return result.text;
}

export async function teamFileBlob(room: FileScope & Pick<TeamRoom, "projectId">, file: TeamFile, signal?: AbortSignal): Promise<Blob> {
  assertFileScope(room, file);
  const parts: BlobPart[] = [];
  let offset = 0;
  for (;;) {
    signal?.throwIfAborted();
    const page = await teamFileRequest(room, { kind: "read", fileId: file.id, offset });
    signal?.throwIfAborted();
    if (page.kind !== "bytes") throw new Error("无法读取群文件");
    const decoded = atob(page.dataBase64);
    if (page.nextOffset !== offset + decoded.length || page.nextOffset > file.size
        || page.done !== (page.nextOffset === file.size) || (!page.done && !decoded.length)) {
      throw new Error("文件分片不完整，请重新读取");
    }
    const bytes = new Uint8Array(decoded.length);
    for (let i = 0; i < decoded.length; i++) bytes[i] = decoded.charCodeAt(i);
    parts.push(bytes);
    if (page.done) return new Blob(parts, { type: file.mimeType });
    offset = page.nextOffset;
  }
}

async function imageForClipboard(room: TeamRoom, file: TeamFile) {
  const blob = await teamFileBlob(room, file);
  if (blob.type === "image/png") return blob;
  const image = await createImageBitmap(blob);
  try {
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("无法复制图片");
    context.drawImage(image, 0, 0);
    return await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob(result => result ? resolve(result) : reject(new Error("无法生成剪贴板图片")), "image/png");
    });
  } finally {
    image.close();
  }
}

export async function copyTeamFile(room: TeamRoom, file: TeamFile): Promise<void> {
  assertFileScope(room, file);
  if (file.preview === "image") {
    await navigator.clipboard.write([new ClipboardItem({ "image/png": imageForClipboard(room, file) })]);
  } else {
    await checkTeamFile(room, file);
    await navigator.clipboard.writeText(reference + file.id);
  }
}

export async function downloadTeamFile(room: TeamRoom, file: TeamFile): Promise<void> {
  assertFileScope(room, file);
  const result = await teamFileRequest(room, { kind: "download", fileId: file.id });
  if (result.kind !== "saved") throw new Error("未收到另存结果");
}

export type ProjectItem = Pick<AiProjectFileEntry, "kind"> & { path: string[] };
export type ProjectCursor = {
  path: string[];
  after: string | null;
  next: ProjectCursor | null;
};

export async function projectFilePage(
  room: TeamRoom, start: ProjectCursor, term: string, signal: AbortSignal, seekName?: string,
) {
  let pending: ProjectCursor | null = start;
  const traversed: ProjectCursor[] = [];
  let skipped = 0;
  const items: ProjectItem[] = [];
  while (pending && !items.length) {
    signal.throwIfAborted();
    const current: ProjectCursor = pending;
    pending = current.next;
    const { path, after } = current;
    const page = await teamFileRequest(room, { kind: "listProject", relativePath: path, after })
      .catch((error: unknown) => {
        if (term && path.length && error instanceof AppCommandError
          && ["ai.project_list_failed", "ai.project_path_invalid"].includes(error.detail.code)) return null;
        throw error;
      });
    signal.throwIfAborted();
    if (!page) { skipped++; continue; }
    if (page.kind !== "entries" || (page.nextAfter !== null && page.nextAfter === after)) {
      throw new Error("项目文件分页异常，请刷新列表");
    }
    if (page.nextAfter) pending = { path, after: page.nextAfter, next: pending };
    if (seekName && !page.entries.some(item => item.name === seekName)) {
      if (!pending) throw new Error("源文件已移动或不存在，请刷新目录");
      traversed.push(pending);
      continue;
    }
    const folders: string[][] = [];
    for (const entry of page.entries) {
      const parts = [...path, entry.name];
      if (!term) items.push({ path: parts, kind: entry.kind });
      else if (entry.kind === "directory") folders.push(parts);
      else if (entry.kind === "unavailable") skipped++;
      else if (entry.name.toLowerCase().includes(term)) items.push({ path: parts, kind: entry.kind });
    }
    for (const child of folders.reverse()) pending = { path: child, after: null, next: pending };
  }
  return { items, skipped, next: pending, traversed };
}
