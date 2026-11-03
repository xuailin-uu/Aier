import { commands, type CloudListRequest } from "../../lib/ipc/bindings";
import { cloudData } from "./ipc";

const MAX_PENDING_LISTS = 8;
let pending = 0;
let tail = Promise.resolve();

// The native catalog has one reader slot. The tree, pinned list and home table
// must serialize rather than collide and each wait through 250 ms busy retries.
export function listCloudDocuments(request: CloudListRequest, signal?: AbortSignal) {
  if (pending >= MAX_PENDING_LISTS) return Promise.reject(new Error("文档目录查询已达到 8 项上限"));
  pending++;
  const operation = tail.then(() => {
    if (signal?.aborted) throw new DOMException("目录查询已取消", "AbortError");
    return cloudData(commands.listCloudDocuments(request));
  });
  tail = operation.then(() => undefined, () => undefined);
  return operation.finally(() => { pending--; });
}
