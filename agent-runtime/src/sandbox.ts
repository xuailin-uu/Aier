import { runtimeDefaults } from "./protocol.js";
import { setTimeout as sleep } from "node:timers/promises";
import { retryDelay } from "./network-retry.js";
import { AsyncLocalStorage } from "node:async_hooks";
import { BaseSandbox, type ExecuteResponse, type FileDownloadResponse, type FileUploadResponse } from "deepagents";
import { tool } from "langchain";
import windowsReads from "./windows-read-commands.json" with { type: "json" };
import { z } from "zod";
import { AgentFailure, type RunControl } from "./protocol.js";

export class SandboxError extends Error {}

export const filesystemTools = ["ls", "read_file", "write_file", "edit_file", "glob", "grep", "execute"] as const;
export const readTools = ["ls", "read_file", "glob", "grep"] as const;

// Normalize structured tool arguments before the SDK validates absolute paths.
// Shell source is code and must retain the user's quoting and escape sequences.
export function wslPath(value: string) {
  const drive = /^(?:\\\\\?\\)?([a-z]):[\\/](.*)$/is.exec(value);
  if (drive) return "/mnt/" + drive[1].toLowerCase() + "/" + drive[2].replaceAll("\\", "/");
  return value.replace(/^\/mnt\/([A-Z])(?=\/|$)/, (_, letter: string) => "/mnt/" + letter.toLowerCase());
}

export function filesystemArgs(name: string, args: Record<string, unknown>) {
  if (!readTools.some(tool => tool === name)) return args;
  const next = { ...args };
  for (const key of ["path", "file_path", "filePath", ...(name === "glob" ? ["pattern"] : [])]) {
    if (typeof next[key] === "string") next[key] = wslPath(next[key]);
  }
  return next;
}

const execution = z.object({ output: z.string(), exitCode: z.number().nullable(), truncated: z.boolean() });
const transfer = z.object({ error: z.enum(["file_not_found", "invalid_path", "is_directory", "permission_denied"]).nullable(),
  data: z.string().optional() });
const activeCall = new AsyncLocalStorage<{ id: string; name: string; partial: boolean; driveSearchTruncated: boolean; receipt?: string }>();

// BaseSandbox still normalizes offsets, resolves MIME types and parses
// the response. Attach typed arguments only while it runs the matching tool.
type ReadQuery = {kind:"read";path:string;offset:number;limit:number}
  | {kind:"grep";path:string;pattern:string};
const snapshotQuery = new AsyncLocalStorage<ReadQuery>();

export function currentToolId() {
  const call = activeCall.getStore();
  if (!call) throw new AgentFailure("ai.agent_tool_not_allowed");
  return call.id;
}

// The SDK owns the seven tools and their schemas. Each private backend request
// stays bound to its originating desktop tool call.
export class DesktopSandbox extends BaseSandbox {
  params = runtimeDefaults;
  readonly id = "desktop-task";
  constructor(private readonly control: RunControl, private readonly project: boolean) { super(); }

  async withCall<T>(call: { id: string; name: string }, run: () => Promise<T>) {
    const scope = { ...call, partial: false, driveSearchTruncated: false, receipt: undefined as string | undefined };
    const result = await activeCall.run(scope, run);
    return { result, ...scope };
  }
  currentCallId() { return currentToolId(); }

  private async request(operation: string, args: Record<string, unknown>) {
    const call = activeCall.getStore();
    if (!call) throw new AgentFailure("ai.agent_tool_not_allowed");
    const request = async () => {
      const reply = await this.control.callSandbox(call.name, call.id, { operation, ...args });
      if (reply.isError) throw new SandboxError(reply.output);
      const result: unknown = JSON.parse(reply.output);
      if (result && typeof result === "object") {
        if ("receipt" in result) call.receipt = JSON.stringify(result.receipt);
        if ("partial" in result && result.partial === true) call.partial = true;
      }
      return result;
    };
    const deadline = performance.now() + this.params.PROBE_TIMEOUT_S * 1000;
    let attempt = 0;
    try {
      for (;;) {
        const result = await request();
        if (!result || typeof result !== "object" || !("retryableProbe" in result) || result.retryableProbe !== true) return result;
        const delay = retryDelay(attempt + 1, null, deadline - performance.now() - 8000, Date.now(), this.params.PROBE_RETRIES, this.params.RETRY_BASE_MS);
        if (delay === null) return result;
        await this.control.emit({ type: "reconnecting", attempt: ++attempt });
        await sleep(delay, undefined, { signal: this.control.abort.signal });
        await this.control.boundary();
        if (performance.now() + 8000 >= deadline) return result;
      }
    } finally {
      if (attempt && !this.control.abort.signal.aborted) await this.control.emit({ type: "reconnecting", attempt: 0 });
    }
  }

  async execute(command: string, timeoutMs?: number): Promise<ExecuteResponse> {
    const readQuery = snapshotQuery.getStore();
    return execution.parse(await this.request("run", { command, timeoutMs, ...(readQuery && {readQuery}) }));
  }

  commandTool() {
    return tool(async ({ command, runtime = "wsl-bash", cwd, timeoutMs, description }) => {
      let result: ExecuteResponse;
      if (runtime === "wsl-bash") {
        if (cwd !== undefined) throw new SandboxError("cwd is a Windows host option. In WSL use cd within the command.");
        result = await this.execute(command, timeoutMs);
      } else {
        result = execution.parse(await this.request("runWindows", { command, runtime, cwd, timeoutMs, description }));
      }
      // Match the pinned SDK's execute response, including legacy calls that omit runtime.
      const parts = [result.output];
      if (result.exitCode !== null) parts.push(`\n[Command ${result.exitCode === 0 ? "succeeded" : "failed"} with exit code ${result.exitCode}]`);
      if (result.truncated) parts.push("\n[Output was truncated due to size limits]");
      return parts.join("");
    }, {
      name: "execute",
      description: "Default wsl-bash is isolated. Never use Windows for staged verification. For other drives, locations outside selected directories and host CPU/process/service queries, use native Windows syntax with the requested absolute target or cwd. Direct reads use windows-powershell or machine-wide PowerShell 7 (windows-pwsh). For user /cmd, /powershell or /pwsh followed by whitespace, pass the remaining source verbatim once in that shell without cwd. Other host commands may require approval."
        + "\nDirect CIM queries: Get-CimInstance <class> | Select-Object <comma-separated property names>, optionally followed by | ConvertTo-Json -Compress. Supported local classes: " + windowsReads.cimClasses.join(", ") + ". For physical memory select TotalVisibleMemorySize,FreePhysicalMemory from Win32_OperatingSystem (KiB)."
        + "\nDirect Windows CMD reads: " + windowsReads.cmd.join(" ; ")
        + "\nDirect Windows PowerShell reads (run each separately):\n" + windowsReads.powershell.join("\n"),
      schema: z.strictObject({
        command: z.string().describe("Shell source, preserving quotes, pipes and native path syntax."),
        description: z.string().trim().min(1).max(180).optional().describe("For Windows commands that need confirmation, describe the action, target and effect on the user in one plain Chinese sentence. Mention changes or interruptions and any uncertainty. Do not paste the command."),
        runtime: z.enum(["wsl-bash", "windows-cmd", "windows-powershell", "windows-pwsh"]).optional(),
        cwd: z.string().max(512).optional().describe("Windows only: absolute local drive directory. Omit for direct diagnostic queries; other Windows commands default to the host user's profile."),
        timeoutMs: z.int().min(1).max(60000).optional().describe("Execution time limit in milliseconds. The system prompt specifies configured defaults and WSL limits."),
      }),
    });
  }

  projectReviewTools() {
    return [
      tool(async ({ directory, offset }) => JSON.stringify(await this.request("list", { directory, offset })), {
        name: "list_project_files",
        description: "List one project directory. Use an empty directory for the project root and follow nextOffset for additional entries.",
        schema: z.strictObject({
          directory: z.string().max(240).default("").describe("Project-relative directory using forward slashes."),
          offset: z.int().min(0).max(2047).default(0),
        }),
      }),
      tool(async ({ path, startLine }) => JSON.stringify(await this.request("read", { path, startLine })), {
        name: "read_project_file",
        description: "Read one page of a UTF-8 project file. firstLine is one-based. Follow nextLine when more context is needed.",
        schema: z.strictObject({
          path: z.string().min(1).max(240).describe("Project-relative file path using forward slashes."),
          startLine: z.int().min(1).max(1048577).default(1),
        }),
      }),
    ];
  }

  projectEditTool() {
    return tool(async ({ action, command }) => {
      if (action === "begin") {
        if (command) throw new SandboxError("begin takes no verification command");
        await this.request("beginEdit", {});
        return "Project edits are staged. Verify the final candidates together before publishing.";
      }
      if (!command?.trim()) throw new SandboxError("verify requires the relevant test command");
      const result = execution.parse(await this.request("verifyEdit", { command }));
      return result.output + "\n[Verification exit code: " + result.exitCode + "]";
    }, {
      name: "project_edit",
      description: "Begin a staged project edit, or run the final check and atomically publish the entire pending change set. A failed check retains the candidates. Use verify itself for the final check.",
      schema: z.strictObject({
        action: z.enum(["begin", "verify"]),
        command: z.string().optional().describe("Required for verify. Runs tests against the read-only candidates."),
      }),
    });
  }

  scriptTool() {
    return tool(async input => {
      const result = execution.parse(await this.request("run", { command: input }));
      return result.output + "\n[Script exit code: " + result.exitCode + "]";
    }, {
      name: "run_script",
      description: "Run an existing Python or Node.js script directly in the task sandbox. Pass literal arguments in order.",
      schema: z.strictObject({
        runtime: z.enum(["python", "node"]),
        file_path: z.string().describe("Absolute script path under /project, /external, or /work"),
        args: z.array(z.string()).max(64).default([]),
      }),
    });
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

  override async ls(path: string) {
    const result = await super.ls(path);
    if (path === "/" && result.files) result.files = result.files.filter(file => file.path === "/work/" || file.path === "/mnt/" || (this.project && (file.path === "/project/" || file.path === "/external/")));
    return result;
  }

  // Searches without a path target the working tree instead of the Linux toolchain.
  override async glob(pattern: string, path = "/") {
    // An absolute drive glob carries its own search root, including a literal
    // filename supplied as the entire pattern.
    const absolute = /^(\/mnt\/[a-z])\/(.+)$/s.exec(pattern);
    if (absolute) {
      path = absolute[1];
      const segments = absolute[2].split("/");
      while (segments.length > 1 && !/[*?\[]/.test(segments[0])) path += "/" + segments.shift();
      pattern = segments.join("/");
    }
    const projectFirst = path === "/";
    if (!projectFirst && path !== "/mnt" && !/^\/mnt\/[a-z](?:\/|$)/.test(path)) return super.glob(pattern, path);
    if (projectFirst) {
      if (!pattern.includes("/")) pattern = "**/" + pattern;
      const local = await super.glob(pattern, this.root);
      if (local.error || local.files?.length) {
        return { ...local, files: local.files?.map(file => ({ ...file, path: this.root + "/" + file.path })) };
      }
      path = "/mnt";
    }
    const found = z.object({ paths: z.array(z.string()), truncated: z.boolean() })
      .parse(await this.request("driveGlob", { path, pattern, projectFirst }));
    const scope = activeCall.getStore();
    if (scope) scope.driveSearchTruncated = found.truncated;
    if (!found.paths.length && found.truncated) return { error: "Drive search incomplete. Narrow the directory or use an absolute drive path." };
    return { files: found.paths.map(path => ({ path })) };
  }
  override async read(filePath: string, offset = 0, limit = 100) {
    if (!filePath.startsWith("/conversation/")) {
      if (!/^\/(project|external|work)\//.test(filePath) || activeCall.getStore()?.name !== "read_file"
        || !Number.isSafeInteger(offset) || !Number.isSafeInteger(limit) || offset < 0 || limit < 1) {
        return super.read(filePath, offset, limit);
      }
      return snapshotQuery.run({kind:"read",path:filePath,offset,limit}, () => super.read(filePath, offset, limit));
    }
    return z.object({ content: z.string().optional(), error: z.string().optional(), totalLines: z.number().optional(),
      startLine: z.number().optional(), endLine: z.number().optional(), nextOffset: z.number().optional() })
      .parse(await this.request("contextRead", { path: filePath, offset, limit: Math.min(limit, 8) }));
  }

  override async grep(pattern: string, path = "/", glob: string | null = null, maxCount: number | null = null) {
    if (path === "/conversation" || path.startsWith("/conversation/")) {
      return z.object({ matches: z.array(z.object({ path: z.string(), line: z.number(), text: z.string() })),
        truncated: z.boolean() }).parse(await this.request("contextGrep", {
        path, pattern, glob, limit: Math.min(maxCount ?? 8, 8),
      }));
    }
    const target = path === "/" ? this.root : path;
    if (!glob && activeCall.getStore()?.name === "grep" && /^\/(project|external|work)(?:\/|$)/.test(target)) {
      return snapshotQuery.run({kind:"grep",path:target,pattern}, () => super.grep(pattern, target, glob, maxCount));
    }
    return super.grep(pattern, target, glob, maxCount);
  }
  private get root() { return this.project ? "/project" : "/work"; }
}
