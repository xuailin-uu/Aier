import { AsyncLocalStorage } from "node:async_hooks";
import { BaseSandbox, type ExecuteResponse, type FileDownloadResponse, type FileUploadResponse } from "deepagents";
import { z } from "zod";
import { AgentFailure, type RunControl } from "./protocol.js";

export class SandboxError extends Error {}

export const filesystemTools = ["ls", "read_file", "write_file", "edit_file", "glob", "grep", "execute"] as const;
export const readTools = ["ls", "read_file", "glob", "grep"] as const;

const execution = z.object({ output: z.string(), exitCode: z.number().nullable(), truncated: z.boolean() });
const transfer = z.object({ error: z.enum(["file_not_found", "invalid_path", "is_directory", "permission_denied"]).nullable(),
  data: z.string().optional() });
const activeCall = new AsyncLocalStorage<{ id: string; name: string; receipt?: string }>();

// The SDK owns the seven tools and their schemas. Only the three backend primitives
// cross the private desktop pipe. Each request stays bound to its originating tool call.
export class DesktopSandbox extends BaseSandbox {
  readonly id = "desktop-task";
  constructor(private readonly control: RunControl, private readonly project: boolean) { super(); }

  async withCall<T>(call: { id: string; name: string }, run: () => Promise<T>) {
    const scope = { ...call, receipt: undefined as string | undefined };
    const result = await activeCall.run(scope, run);
    return { result, receipt: scope.receipt };
  }
  private async request(operation: string, args: Record<string, unknown>) {
    const call = activeCall.getStore();
    if (!call) throw new AgentFailure("ai.agent_tool_not_allowed");
    const reply = await this.control.callSandbox(call.name, call.id, { operation, ...args });
    if (reply.isError) throw new SandboxError(reply.output);
    const result: unknown = JSON.parse(reply.output);
    if (result && typeof result === "object") {
      if ("receipt" in result) call.receipt = JSON.stringify(result.receipt);
      if ("partial" in result && result.partial === true) this.partial = true;
    }
    return result;
  }

  async execute(command: string): Promise<ExecuteResponse> {
    return execution.parse(await this.request("run", { command }));
  }

  async uploadFiles(files: Array<[string, Uint8Array]>): Promise<FileUploadResponse[]> {
    const results: FileUploadResponse[] = [];
    for (const [path, content] of files) {
      const { error } = transfer.parse(await this.request("upload", { path, data: Buffer.from(content).toString("base64") }));
      results.push({ path, error });
    }
    return results;
  }

  async downloadFiles(paths: string[]): Promise<FileDownloadResponse[]> {
    const files: FileDownloadResponse[] = [];
    for (const path of paths) {
      const { data, error } = transfer.parse(await this.request("download", { path }));
      files.push({ path, error, content: data === undefined ? null : Buffer.from(data, "base64") });
    }
    return files;
  }

  partial = false;
  override async ls(path: string) {
    const result = await super.ls(path);
    if (path === "/" && result.files) result.files = result.files.filter(file => file.path === "/work/" || (this.project && (file.path === "/project/" || file.path === "/external/")));
    return result;
  }

  // Searches without a path target the working tree instead of the Linux toolchain.
  override glob(pattern: string, path = "/") { return super.glob(pattern, path === "/" ? this.root : path); }
  override grep(pattern: string, path = "/", glob: string | null = null, maxCount: number | null = null) {
    return super.grep(pattern, path === "/" ? this.root : path, glob, maxCount);
  }
  private get root() { return this.project ? "/project" : "/work"; }
}
