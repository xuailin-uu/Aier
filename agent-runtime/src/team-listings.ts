import { z } from "zod";
import { fingerprint } from "./subagents/context.js";

const publication = z.object({
  status: z.literal("written_and_verified"),
  operations: z.array(z.object({ operation: z.string(), path: z.string().startsWith("/project/") })),
  readback: z.record(z.string(), z.string().regex(/^[a-f0-9]{64}$/i)),
});

export function opensListingWindow(name: string, args: Record<string, unknown>, afterPublication: boolean,
  receipt: Record<string, unknown> | undefined) {
  if (!receipt || receipt.exitCode !== 0 || receipt.error !== null || receipt.reused ||
    receipt.partial !== false || receipt.listingTruncated !== false) return false;
  if (name === "execute") return afterPublication && !receipt.status && !receipt.changeSummary;
  if (name !== "project_edit" || args.action !== "verify") return false;
  const parsed = publication.safeParse(receipt);
  if (!parsed.success) return false;
  const files = new Set(Object.keys(parsed.data.readback));
  return files.size > 0 && parsed.data.operations.every(({ operation, path }) =>
    ["mkdir", "rmdir", "delete"].includes(operation)
      || (["create", "modify", "move", "copy", "replace"].includes(operation) && files.delete(path))) && !files.size;
}

export function projectListingKey(name: string, args: Record<string, unknown>) {
  const { path, pattern } = args;
  if (name !== "ls" && name !== "glob") return;
  if (typeof path !== "string" || !/^\/project(?:\/|$)/.test(path) || path.includes("\\") || path.split("/").includes("..")) return;
  if (name === "glob" && (typeof pattern !== "string" || pattern.startsWith("/") || pattern.includes("\\")
      || pattern.split("/").includes(".."))) return;
  if (Object.keys(args).some(key => key !== "path" && !(key === "pattern" && name === "glob"))) return;
  return fingerprint([name, path, pattern]);
}
