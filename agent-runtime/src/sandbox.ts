import { COMMAND_TIMEOUT_MAX_MS, runtimeDefaults } from "./protocol.js";
import { setTimeout as sleep } from "node:timers/promises";
import { retryDelay } from "./network-retry.js";
import { AsyncLocalStorage } from "node:async_hooks";
import { createHash } from "node:crypto";
import { BaseSandbox, type FileDownloadResponse, type FileUploadResponse } from "deepagents";
import { tool } from "langchain";
import { ToolMessage } from "@langchain/core/messages";
import windowsReads from "./windows-read-commands.json" with { type: "json" };
import { z } from "zod";
import { AgentFailure, type RunControl } from "./protocol.js";

export class SandboxError extends Error {}

export const commandClass = z.enum(["ordinary", "long", "download", "proxy"]);
export function wslRuntimeUnavailable(error: unknown) {
  return typeof error === "string" && /^ai\.task_(?:shell|runtime)_unavailable(?:\s*:|$)/.test(error);
}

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

const execution = z.object({ output: z.string(), exitCode: z.number().nullable(), truncated: z.boolean(),
  error: z.string().nullable().optional(), notStarted: z.boolean().optional() });
const transfer = z.object({ error: z.enum(["file_not_found", "invalid_path", "is_directory", "permission_denied"]).nullable(),
  data: z.string().optional() });
const completeSnapshotRun = execution.extend({
  exitCode: z.literal(0), error: z.null(), partial: z.literal(false), truncated: z.literal(false),
  notStarted: z.literal(false).optional(),
});
type SandboxCall = { id: string; name: string; checkSnapshot?: boolean };
const activeCall = new AsyncLocalStorage<SandboxCall & { completeRun: boolean; partial: boolean; driveSearchTruncated: boolean; driveSearchNext?: { path: string; pattern: string; matches: number }; receipt?: string; wslUnavailable?: boolean; gitUnavailable?: boolean; promoted?: boolean }>();

// BaseSandbox still normalizes offsets, resolves MIME types and parses
// the response. Attach typed arguments only while it runs the matching tool.
type ReadQuery = {kind:"read";path:string;offset:number;limit:number}
  | {kind:"grep";path:string;pattern:string};
const snapshotQuery = new AsyncLocalStorage<ReadQuery>();

type EditTransfer = {
  download?: { path: string; baseSha256: string };
  upload?: { path: string; sha256: string };
};
const editTransfer = new AsyncLocalStorage<EditTransfer>();
const stagedEdit = z.looseObject({ status: z.literal("staging"), error: z.null(), exitCode: z.literal(0) });

export function currentToolId() {
  const call = activeCall.getStore();
  if (!call) throw new AgentFailure("ai.agent_tool_not_allowed");
  return call.id;
}

// The SDK owns the seven tools and their schemas. Each private backend request
// stays bound to its originating desktop tool call.
export class DesktopSandbox extends BaseSandbox {
  params = runtimeDefaults;
  trackBackgroundCommand?: (handle: string, timeoutMs: number) => void;
  readonly id = "desktop-task";
  constructor(private readonly control: RunControl, private readonly project: boolean) { super(); }

  async withCall<T>(call: SandboxCall, run: () => Promise<T>) {
    const scope = { ...call, completeRun: false, partial: false, driveSearchTruncated: false, driveSearchNext: undefined as { path: string; pattern: string; matches: number } | undefined, receipt: undefined as string | undefined, wslUnavailable: false, gitUnavailable: false, promoted: false };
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
        if (call.checkSnapshot && (operation === "run" || operation === "verifyEdit")) {
          const run = completeSnapshotRun.safeParse(result);
          const listing = call.name === "ls" || call.name === "glob";
          call.completeRun = run.success && (!listing || (
            Buffer.byteLength(run.data.output) <= this.params.EVIDENCE_THRESHOLD_BYTES
            && run.data.output.trim().split("\n").every(line => /^\d+\t\d+(?:\.\d+)?\t[^\t]+\t\/project\//.test(line))));
        }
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

  async execute(command: string, timeoutMs?: number): Promise<z.infer<typeof execution>> {
    const readQuery = snapshotQuery.getStore();
    return execution.parse(await this.request("run", { command, timeoutMs, ...(readQuery && {readQuery}) }));
  }

  private async commandResult(args: Record<string, unknown>) {
    const raw = await this.request("run", { ...args, ...(this.trackBackgroundCommand && { autoBackground: true }) });
    const promoted = z.object({
      backgroundHandle: z.string().regex(/^[0-9a-f]{64}$/),
      timeoutMs: z.int().positive().max(COMMAND_TIMEOUT_MAX_MS),
    }).safeParse(raw);
    if (promoted.success && this.trackBackgroundCommand) {
      const { backgroundHandle, timeoutMs } = promoted.data;
      this.trackBackgroundCommand(backgroundHandle, timeoutMs);
      const call = activeCall.getStore();
      if (call) call.promoted = true;
      return { handle: backgroundHandle };
    }
    return { result: execution.parse(raw) };
  }

  commandTool() {
    return tool(async ({ command, runtime = "wsl-bash", cwd, timeoutMs, description, commandClass, retryOf, fallbackOf }, context) => {
      let result: z.infer<typeof execution>;
      if (runtime === "wsl-bash") {
        if (cwd !== undefined) throw new SandboxError("cwd is a Windows host option. In WSL use cd within the command.");
        const outcome = await this.commandResult({ command, timeoutMs, commandClass, retryOf });
        if (outcome.handle !== undefined) return "Command is running in the background. Continue independent work and collect this handle with the task tool: " + outcome.handle;
        result = outcome.result;
        const call = activeCall.getStore();
        if (call && ((result.notStarted && wslRuntimeUnavailable(result.error)) || (!result.error && [126, 127].some(code => code === result.exitCode)))) {
          call.wslUnavailable = true;
        }
      } else {
        result = execution.parse(await this.request("runWindows", { command, runtime, cwd, timeoutMs, description, commandClass, fallbackOf }));
        const call = activeCall.getStore();
        if (call && runtime === "git-bash" && !result.error && [126, 127].includes(result.exitCode ?? 0)) {
          call.gitUnavailable = true;
        }
      }
      // Match the pinned SDK's execute response, including legacy calls that omit runtime.
      const parts = [result.output];
      if (result.exitCode !== null) parts.push(`\n[Command ${result.exitCode === 0 ? "succeeded" : "failed"} with exit code ${result.exitCode}]`);
      if (result.truncated) parts.push("\n[Output was truncated due to size limits]");
      const content = parts.join("");
      return commandClass !== undefined && (result.error || result.exitCode !== 0)
        ? new ToolMessage({ name: "execute", tool_call_id: context.toolCall?.id ?? "", content, status: "error" })
        : content;
    }, {
      name: "execute",
      description: "Default wsl-bash is isolated. Never use Windows for staged verification. For other drives, locations outside selected directories and host CPU/process/service queries, use native Windows syntax with the requested absolute target or cwd. Direct reads use windows-powershell or machine-wide PowerShell 7 (windows-pwsh). For user /cmd, /powershell or /pwsh followed by whitespace, pass the remaining source verbatim once in that shell without cwd. Other host commands may require approval."
        + "\nDirect CIM queries: Get-CimInstance <class> | Select-Object <comma-separated property names>, optionally followed by | ConvertTo-Json -Compress. Supported local classes: " + windowsReads.cimClasses.join(", ") + ". For physical memory select TotalVisibleMemorySize,FreePhysicalMemory from Win32_OperatingSystem (KiB)."
        + "\nDirect Windows CMD reads: " + windowsReads.cmd.join(" ; ")
        + "\nDirect Windows PowerShell reads (run each separately):\n" + windowsReads.powershell.join("\n"),
      schema: z.strictObject({
        command: z.string().describe("Shell source, preserving quotes, pipes and native path syntax."),
        description: z.string().trim().min(1).max(180).optional().describe("For Windows commands that need confirmation, describe the action, target and effect on the user in one plain Chinese sentence. Mention changes or interruptions and any uncertainty. Do not paste the command."),
        runtime: z.enum(["wsl-bash", "git-bash", "windows-cmd", "windows-powershell", "windows-pwsh"]).optional(),
        cwd: z.string().max(512).optional().describe("Windows only: absolute local drive directory. Omit for direct diagnostic queries; other Windows commands default to the host user's profile."),
        timeoutMs: z.int().min(1).max(COMMAND_TIMEOUT_MAX_MS).optional().describe("Command deadline in milliseconds. Omit to use the configured default for the execution environment."),
        commandClass: commandClass.optional(),
        retryOf: z.string().min(1).optional(),
        fallbackOf: z.string().min(1).max(128).optional(),
      }),
    });
  }

  projectReviewTools() {
    return [
      tool(async ({ directory, offset, after }) => JSON.stringify(await this.request("list", { directory, offset, after })), {
        name: "list_project_files",
        description: "List one project directory. Use an empty directory for the project root. Pass nextAfter as after to continue in the same directory.",
        schema: z.strictObject({
          directory: z.string().max(240).default("").describe("Project-relative directory using forward slashes."),
          offset: z.int().min(0).max(2047).default(0),
          after: z.string().min(1).optional(),
        }),
      }),
      tool(async ({ path, startLine, byteOffset }) => JSON.stringify(await this.request("read", { path, startLine, byteOffset })), {
        name: "read_project_file",
        description: "Read one page of a UTF-8 project file. firstLine is one-based. Pass nextLine as startLine and nextByteOffset as byteOffset to continue, including within a long line.",
        schema: z.strictObject({
          path: z.string().min(1).max(240).describe("Project-relative file path using forward slashes."),
          startLine: z.int().positive().default(1),
          byteOffset: z.int().nonnegative().optional(),
        }),
      }),
    ];
  }

  projectEditTool() {
    return tool(async ({ action, command, path, version }) => {
      if (action === "refresh" || action === "resolve") {
        if (!path || command || (action === "resolve" ? !version : version !== undefined)) throw new SandboxError("refresh requires path only. resolve requires path and reviewed version.");
        return JSON.stringify(await this.request("refreshEdit", { path, version }));
      }
      if (path !== undefined || version !== undefined) throw new SandboxError("path and version are only for conflicts");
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
      description: "Begin a staged project edit, or run the final check and atomically publish the entire pending change set. A failed check retains the candidates. On file conflict refresh only that path. Read current from the returned /work copy (null means deleted), compare with the staged file and merge using edit_file. Ask about incompatible changes or deletion before proceeding. Then resolve with the reviewed version and verify again.",
      schema: z.strictObject({
        action: z.enum(["begin", "verify", "refresh", "resolve"]),
        path: z.string().optional().describe("Conflicting staged /project or /external file."),
        version: z.string().optional().describe("Exact version returned by refresh, only for resolve."),
        command: z.string().optional().describe("Required for verify. Runs tests against the read-only candidates."),
      }),
    });
  }

  webPreviewTool(allowCommand = false, checkOnly = false) {
    const selector = z.string().min(1);
    const step = z.union([
      z.strictObject({ action: z.enum(["reload", "restart"]) }),
      z.strictObject({ action: z.enum(["click", "visible", "check", "uncheck"]), selector }),
      z.strictObject({ action: z.enum(["fill", "select", "press", "expectText"]), selector, value: z.string() }),
    ]);
    return tool(async ({ action, path, assets, ...check }, context) => {
      if (action === "check") {
        if (assets !== undefined || !check.port || (path !== undefined && !/^\/(?!\/)[^\\\p{Cc}]*$/u.test(path))) {
          throw new SandboxError("Check needs port and a local route such as /. Omit assets.");
        }
        if (check.command !== undefined && (!allowCommand || !check.command.trim())) {
          throw new SandboxError("Custom foreground services need command permission. Omit command for a static site.");
        }
        if (check.steps?.some(step => step.action === "restart") && !check.command) {
          throw new SandboxError("Restart needs an authorized foreground service command.");
        }
        const result = z.looseObject({ status: z.string(), verified: z.boolean() })
          .parse(await this.request("check", { path, ...check }));
        return new ToolMessage({ name: "web_preview", tool_call_id: context.toolCall?.id ?? "",
          status: result.status === "passed" && result.verified ? "success" : "error", content: JSON.stringify(result) });
      }
      if (Object.values(check).some(v => v !== undefined)) throw new SandboxError("Service and browser settings only apply to check.");
      if (action === "stop") {
        if (path !== undefined || assets !== undefined) throw new SandboxError("Omit path and assets when stopping a preview.");
        return JSON.stringify(await this.request("stop", {}));
      }
      if (!path?.trim()) throw new SandboxError("Specify the committed HTML entry path under /project.");
      return JSON.stringify(await this.request("open", { path, assets }));
    }, {
      name: "web_preview",
      description: "Open committed HTML on a managed local HTTP preview with optional assets, or stop the live preview. Check separately runs headless Chromium on a disposable offline project copy (including staged files), performs steps in order and returns a viewport PNG path. Only the service started by this check is reachable. No project writeback. Report missing dependencies and failed or untested steps."
        + (allowCommand ? " Supply a foreground service command listening on 127.0.0.1 at port, or omit for a static site." : " Static server only. Omit command."),
      schema: z.strictObject({
        action: checkOnly ? z.literal("check") : z.enum(["open", "stop", "check"]),
        path: z.string().optional().describe("Open: committed HTML file. Check: local route beginning with / (default /)."),
        assets: z.boolean().optional(),
        port: z.int().min(1).max(65535).optional().describe("Required for check. Private to this call."),
        command: z.string().optional(),
        steps: z.array(step).optional().describe("Playwright selectors. expectText waits for visible text containing value. reload refreshes the page. restart needs command and reopens the original route with a new service and browser on the same project copy. Only project data survives restart. Use synthetic data."),
        timeoutMs: z.int().positive().max(COMMAND_TIMEOUT_MAX_MS).optional(),
        recheckEnvironment: z.boolean().optional().describe("Set only after the unavailable browser environment has changed."),
      }),
    });
  }

  scriptTool() {
    return tool(async ({ timeoutMs, commandClass, ...input }, context) => {
      const outcome = await this.commandResult({ command: input, timeoutMs, commandClass });
      if (outcome.handle !== undefined) return "Script is running in the background. Continue independent work and collect this handle with the task tool: " + outcome.handle;
      const { result } = outcome;
      const content = result.output + "\n[Script exit code: " + result.exitCode + "]";
      return commandClass !== undefined && (result.error || result.exitCode !== 0)
        ? new ToolMessage({ name: "run_script", tool_call_id: context.toolCall?.id ?? "", content, status: "error" })
        : content;
    }, {
      name: "run_script",
      description: "Run an existing Python, Node.js or Bash script in WSL with literal arguments.",
      schema: z.strictObject({
        runtime: z.enum(["python", "node", "bash"]),
        file_path: z.string().describe("Absolute script path under /project, /external, /outputs or /work"),
        args: z.array(z.string()).max(64).default([]),
        timeoutMs: z.int().min(1).max(COMMAND_TIMEOUT_MAX_MS).optional(),
        commandClass: commandClass.optional(),
      }),
    });
  }

  override async edit(path: string, oldString: string, newString: string, replaceAll = false) {
    const call = activeCall.getStore();
    const run = () => super.edit(path, oldString, newString, replaceAll);
    if (!this.project || call?.name !== "edit_file" || !path.startsWith("/project/")) return run();

    const edit: EditTransfer = {};
    const result = await editTransfer.run(edit, run);
    if (this.control.abort.signal.aborted || edit.download?.path !== path) return result;
    if (result.error && !edit.upload && !call.receipt) {
      call.receipt = JSON.stringify({ status: "rejected_before_upload", ...edit.download, message: result.error });
    } else if (!result.error && result.path === path && edit.upload?.path === path && call.receipt) {
      const staged = stagedEdit.safeParse(JSON.parse(call.receipt));
      if (staged.success) {
        call.receipt = JSON.stringify({ ...staged.data, editProof: { ...edit.download, sha256: edit.upload.sha256 } });
      }
    }
    return result;
  }

  async uploadFiles(files: Array<[string, Uint8Array]>): Promise<FileUploadResponse[]> {
    const results: FileUploadResponse[] = [];
    for (const [path, content] of files) {
      const edit = editTransfer.getStore();
      if (edit) edit.upload = { path, sha256: createHash("sha256").update(content).digest("hex") };
      const { error } = transfer.parse(await this.request("upload", { path, data: Buffer.from(content).toString("base64") }));
      results.push({ path, error });
    }
    return results;
  }

  async downloadFiles(paths: string[]): Promise<FileDownloadResponse[]> {
    const files: FileDownloadResponse[] = [];
    for (const path of paths) {
      const { data, error } = transfer.parse(await this.request("download", { path }));
      const content = data === undefined ? null : Buffer.from(data, "base64");
      const edit = editTransfer.getStore();
      // Buffer.from tolerates malformed base64, including inputs that decode to an empty file.
      if (edit && !error && content && content.toString("base64") === data) {
        edit.download = { path, baseSha256: createHash("sha256").update(content).digest("hex") };
      }
      files.push({ path, error, content });
    }
    return files;
  }

  override async ls(path: string) {
    const result = await super.ls(path);
    if (path === "/" && result.files) result.files = result.files.filter(file => ["/work/", "/mnt/", "/upfiles/", "/outputs/"].includes(file.path) || (this.project && (file.path === "/project/" || file.path === "/external/")));
    return result;
  }

  // Searches without a path target the working tree instead of the Linux toolchain.
  override async glob(pattern: string, path = "/") {
    // An absolute drive glob carries its own search root, including a literal
    // filename supplied as the entire pattern.
    const workspace = /^\/(upfiles|outputs)\/(.+)$/s.exec(pattern);
    if (workspace) {
      const root = "/" + workspace[1];
      const matches = await super.glob(workspace[2], root);
      return { ...matches, files: matches.files?.map(file => ({ ...file, path: root + "/" + file.path })) };
    }
    const continuation = path.startsWith("/mnt/.glob-page/");
    const absolute = continuation ? null : /^(\/mnt\/[a-z])\/(.+)$/s.exec(pattern);
    if (absolute) {
      path = absolute[1];
      const segments = absolute[2].split("/");
      while (segments.length > 1 && !/[*?\[]/.test(segments[0])) path += "/" + segments.shift();
      pattern = segments.join("/");
    }
    const projectFirst = path === "/";
    if (!continuation && !projectFirst && path !== "/mnt" && !/^\/mnt\/[a-z](?:\/|$)/.test(path)) return super.glob(pattern, path);
    if (projectFirst) {
      if (!pattern.includes("/")) pattern = "**/" + pattern;
      const local = await super.glob(pattern, this.root);
      if (local.error || local.files?.length) {
        return { ...local, files: local.files?.map(file => ({ ...file, path: this.root + "/" + file.path })) };
      }
      path = "/mnt";
    }
    const found = z.object({ paths: z.array(z.string()), truncated: z.boolean(), nextPath: z.string().optional() })
      .parse(await this.request("driveGlob", { path, pattern, projectFirst }));
    const scope = activeCall.getStore();
    if (scope) {
      scope.driveSearchTruncated = found.truncated;
      scope.driveSearchNext = found.nextPath ? { path: found.nextPath, pattern, matches: found.paths.length } : undefined;
    }
    if (!found.paths.length && found.truncated && !found.nextPath) return { error: "Drive search incomplete. Narrow the directory or use an absolute drive path." };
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
    const page = z.object({ content: z.string().optional(), error: z.string().optional(), totalLines: z.number().optional(),
      startLine: z.number().optional(), endLine: z.number().optional(), nextOffset: z.number().optional(),
      nextPath: z.string().optional() })
      .parse(await this.request("contextRead", { path: filePath, offset, limit: Math.min(limit, 8) }));
    if (page.nextPath && page.content !== undefined) {
      page.content += "\n[Line continues. Read path " + page.nextPath + " with offset 0.]";
    }
    return page;
  }

  async searchConversation({ pattern, path, glob, cursor }: {
    pattern: string; path: string; glob?: string | null; cursor?: unknown;
  }, limit = 8) {
    return z.object({
      matches: z.array(z.object({ path: z.string(), line: z.number(), text: z.string() })),
      truncated: z.boolean(),
      nextCursor: z.strictObject({ path: z.string(), line: z.int().nonnegative() }).optional(),
    }).parse(await this.request("contextGrep", { path, pattern, glob, cursor, limit }));
  }

  override async grep(pattern: string, path = "/", glob: string | null = null, maxCount: number | null = null) {
    if (path === "/conversation" || path.startsWith("/conversation/")) {
      return this.searchConversation({ path, pattern, glob }, Math.min(maxCount ?? 8, 8));
    }
    const target = path === "/" ? this.root : path;
    if (!glob && activeCall.getStore()?.name === "grep" && /^\/(project|external|work)(?:\/|$)/.test(target)) {
      return snapshotQuery.run({kind:"grep",path:target,pattern}, () => super.grep(pattern, target, glob, maxCount));
    }
    return super.grep(pattern, target, glob, maxCount);
  }
  private get root() { return this.project ? "/project" : "/work"; }
}
