import { commands } from "../../lib/ipc/bindings";
import { commandData } from "../local-terminal/ipc";

export type ProjectPath = { key: string; parts: string[]; title: string };
export type ProjectMatch = ProjectPath & { line?: number; excerpt?: string };
export type ProjectResults = { matches: ProjectMatch[]; skipped: number; failed: number };
export const projectPath = (parts: string[]): ProjectPath => ({
  parts, key: JSON.stringify(parts), title: parts.at(-1) ?? "",
});

// Sequential batches let cancellation stop traversal between IPC calls. A
// failed directory cannot suppress results from its siblings.
export async function searchProject(projectId: string, term: string, content: boolean, signal: AbortSignal,
  progress: (results: ProjectResults) => void): Promise<ProjectResults> {
  const pending: string[][] = [[]];
  const matches: ProjectMatch[] = [];
  let skipped = 0;
  let failed = 0;
  let published = 0;
  const needle = term.toLowerCase();
  while (pending.length) {
    signal.throwIfAborted();
    const relativePath = pending.pop()!;
    const request = { projectId, relativePath };
    try {
      const entries = await commandData(commands.listAiProjectFiles(request));
      const names: string[] = [];
      const folders: string[][] = [];
      for (const { name, kind } of entries) {
        if (kind === "directory") folders.push([...relativePath, name]);
        else if (kind === "unavailable") skipped++;
        else if (content) names.push(name);
        else if (name.toLowerCase().includes(needle)) matches.push(projectPath([...relativePath, name]));
      }
      pending.push(...folders.reverse());
      for (let i = 0; i < names.length; i += 32) {
        signal.throwIfAborted();
        const hits = await commandData(commands.searchAiProjectFiles(request, names.slice(i, i + 32), term));
        for (const hit of hits) {
          if (hit.kind === "skipped") skipped++;
          else matches.push({ ...projectPath([...relativePath, hit.name]), line: hit.line, excerpt: hit.excerpt });
        }
      }
    } catch (error) {
      if (signal.aborted || !relativePath.length) throw error;
      failed++;
    }
    if (!signal.aborted && performance.now() - published > 150) {
      published = performance.now();
      progress({ matches: matches.slice(), skipped, failed });
    }
  }
  return { matches, skipped, failed };
}
