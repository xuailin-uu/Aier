import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { commands, type DirectoryEntry, type DirectorySize } from "../../lib/ipc/bindings";
import { fileCommandData, fileErrorMessage } from "./ipc";
import { formatFileSize } from "./model";

// Leave at least one of the four shared host workers for foreground navigation.
// A detached row removes its queued work immediately. In-flight IPC owns its slot
// until the host really completes, even if the caller has gone away.
export function fileWorkQueue(limit: number) {
  let active = 0;
  const waiting = new Set<() => void>();
  return async function run<T>(signal: AbortSignal, work: () => Promise<T>): Promise<T> {
    signal.throwIfAborted();
    if (active >= limit) {
      await new Promise<void>((resolve, reject) => {
        const start = () => {
          signal.removeEventListener("abort", cancel);
          waiting.delete(start);
          active++;
          resolve();
        };
        const cancel = () => {
          waiting.delete(start);
          reject(signal.reason);
        };
        waiting.add(start);
        signal.addEventListener("abort", cancel, { once: true });
      });
    } else active++;
    try {
      signal.throwIfAborted();
      return await work();
    } finally {
      active--;
      waiting.values().next().value?.();
    }
  };
}

const loadDetail = fileWorkQueue(2);
const scanFolder = fileWorkQueue(1);

export function useFileDetails(entry: DirectoryEntry, visible: boolean) {
  return useQuery({
    queryKey: ["file-manager-details", entry.entryRef, entry.modifiedAt, entry.sizeBytes],
    queryFn: ({ signal }) => loadDetail(signal, () => fileCommandData(commands.readFileItemDetails(entry.entryRef))),
    enabled: visible && !entry.isDirectory && !entry.isSymlink,
    retry: false,
    staleTime: Infinity,
    gcTime: 0,
  }).data;
}

type Scan = { bytes: number | null; text: string; title: string };
export function sizeSummary(size: DirectorySize): Scan {
  const { skippedEntries, sizeBytes } = size;
  if (skippedEntries && !sizeBytes) {
    return { bytes: null, text: "—", title: "无法完整统计，跳过 " + skippedEntries + " 项" };
  }
  const text = (skippedEntries ? "≥ " : "") + formatFileSize(sizeBytes);
  return { bytes: sizeBytes, text, title: skippedEntries ? text + "，跳过 " + skippedEntries + " 项" : text };
}

export function useFolderSizes(folders: string[], revision: number) {
  const client = useQueryClient();
  const completed = useRef(new Map<string, Scan>());
  const [sizes, setSizes] = useState(new Map<string, Scan>());
  const visible = useRef<string[]>([]);

  useEffect(() => {
    completed.current = new Map();
    setSizes(new Map());
  }, [revision]);

  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    const scans = completed.current;
    const pending = new Set(folders.filter((ref) => !scans.has(ref)));
    let timer: ReturnType<typeof setTimeout> | undefined;
    const publish = () => {
      timer = undefined;
      if (!signal.aborted) setSizes(new Map(scans));
    };
    const scan = async () => {
      while (pending.size && !signal.aborted) {
        const entryRef = visible.current.find((id) => pending.has(id)) ?? pending.values().next().value;
        if (!entryRef) break;
        pending.delete(entryRef);
        try {
          const size = await scanFolder(signal, () =>
            client.fetchQuery({
              queryKey: ["file-manager-size", entryRef, revision],
              queryFn: () => fileCommandData(commands.calculateDirectorySize({ entryRef })),
              retry: false,
              gcTime: 0,
            }),
          );
          if (!signal.aborted) scans.set(entryRef, sizeSummary(size));
        } catch (error) {
          if (!signal.aborted) scans.set(entryRef, { bytes: null, text: "—", title: fileErrorMessage(error) });
        }
        if (!signal.aborted && !timer) timer = setTimeout(publish, 100);
      }
    };
    // Rapid navigation should never start a recursive scan for each transient folder.
    const start = setTimeout(() => void scan(), 160);
    if (scans.size) publish();
    return () => {
      controller.abort();
      clearTimeout(start);
      clearTimeout(timer);
    };
  }, [client, folders, revision]);
  return { sizes, visible };
}
