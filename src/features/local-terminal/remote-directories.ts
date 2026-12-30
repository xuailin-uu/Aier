import type { QueryClient } from "@tanstack/react-query";
import { commands, type DirectoryListing } from "../../lib/ipc/bindings";
import { commandData } from "./ipc";

export const MAX_DIRECTORY_HISTORY = 50;
// Match the transfer metadata budget per live session. This only evicts snapshots,
// never entries in a response. Account for UTF-16 paths and per-entry structure.
const snapshotBudget = 65_536 * 40;

function estimate(path: string, listing: DirectoryListing) {
  let bytes = 256 + 2 * (path.length + (listing.parent?.directoryRef.length ?? 0)
    + (listing.parent?.displayPath.length ?? 0));
  for (const entry of listing.entries) {
    bytes += 256 + 2 * (entry.entryRef.length + entry.displayPath.length + entry.name.length
      + (entry.modifiedAt?.length ?? 0) + (entry.createdAt?.length ?? 0));
  }
  return bytes;
}

// One owner per connected terminal. QueryClient coalesces simultaneous tree,
// history and transfer reads. A snapshot is display-only and always revalidated.
export class RemoteDirectories {
  private readonly sizes = new Map<string, number>();
  private bytes = 0;
  private generation = 0;
  private fast = false;
  private readonly listeners = new Set<() => void>();

  get accelerated() { return this.fast; }

  setAccelerated(enabled: boolean) {
    if (enabled === this.fast) return;
    this.fast = enabled;
    this.invalidate();
  }

  constructor(private readonly client: QueryClient, readonly sessionId: string) {}

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };
  revision = () => this.generation;

  private key(path: string) {
    return ["terminal-remote-directory", this.sessionId, this.generation, path] as const;
  }

  snapshot(path: string) {
    return this.client.getQueryData<DirectoryListing>(this.key(path));
  }

  invalidate() {
    const previous = this.generation++;
    this.client.removeQueries({ queryKey: ["terminal-remote-directory", this.sessionId, previous] });
    this.sizes.clear();
    this.bytes = 0;
    for (const notify of this.listeners) notify();
  }

  private forget(path: string) {
    this.bytes -= this.sizes.get(path) ?? 0;
    this.sizes.delete(path);
  }

  async read(path: string) {
    const queryKey = this.key(path);
    const generation = this.generation;
    const accelerated = this.fast;
    try {
      const result = await this.client.fetchQuery({
        queryKey, retry: false, staleTime: 0, gcTime: Infinity, networkMode: "always",
        queryFn: () => commandData(commands.listRemoteDirectoryEntries({ sessionId: this.sessionId, path, accelerated })),
      });
      if (generation !== this.generation) throw new Error("目录已失效");
      const bytes = estimate(path, result);
      if (bytes > snapshotBudget) {
        this.forget(path);
        this.client.removeQueries({ queryKey, exact: true });
        return result;
      }
      this.forget(path);
      this.sizes.set(path, bytes);
      this.bytes += bytes;
      while (this.bytes > snapshotBudget || this.sizes.size > MAX_DIRECTORY_HISTORY) {
        const oldest = this.sizes.keys().next().value;
        if (oldest === undefined) break;
        this.forget(oldest);
        this.client.removeQueries({ queryKey: this.key(oldest), exact: true });
      }
      return result;
    } catch (error) {
      if (generation === this.generation) {
        this.forget(path);
        this.client.removeQueries({ queryKey, exact: true });
      }
      throw error;
    }
  }
}
