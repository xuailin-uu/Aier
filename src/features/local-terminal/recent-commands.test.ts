import { describe, expect, it } from "vitest";

import type { RecentTerminalCommand } from "../../lib/ipc/bindings";
import {
  commandHistoryRecorder,
  encodeCommandInsertion,
  recentCommandsForShell,
  updateRecentCommands,
} from "./recent-commands";

describe("最近命令 LRU", () => {
  it("只在同一 Shell 历史组内去重并移到首位", () => {
    const current: RecentTerminalCommand[] = [
      { id: "old", shellKind: "cmd", command: "echo one\r\necho two", usedAt: "1" },
      { id: "keep", shellKind: "powerShell7", command: "Get-Date", usedAt: "0" },
    ];
    const next = updateRecentCommands(current, "powerShell7", "echo one\necho two", "2", "new");
    expect(next.map((item) => item.id)).toEqual(["new", "old", "keep"]);
    expect(next[0]?.command).toBe("echo one\necho two");
  });

  it("每个 Shell 历史组最多保留 20 条且保留大小写和内部空白", () => {
    let current: RecentTerminalCommand[] = [];
    for (let index = 0; index < 25; index += 1) {
      current = updateRecentCommands(current, "cmd", `Echo  value ${index}`, `${index}`, `${index}`);
    }
    expect(current).toHaveLength(20);
    expect(current[0]?.command).toBe("Echo  value 24");
  });

  it("PowerShell 7 与 Windows PowerShell 共享历史，CMD、Bash 与 WSL 相互隔离", () => {
    const commands: RecentTerminalCommand[] = [
      { id: "pwsh", shellKind: "powerShell7", command: "Get-Date", usedAt: "3" },
      { id: "powershell", shellKind: "windowsPowerShell", command: "Get-Item", usedAt: "2" },
      { id: "cmd", shellKind: "cmd", command: "dir", usedAt: "1" },
      { id: "bash", shellKind: "bash", command: "ls", usedAt: "0" },
      { id: "wsl", shellKind: "wslDefault", command: "ls", usedAt: "0" },
    ];

    expect(recentCommandsForShell(commands, "windowsPowerShell").map((item) => item.id)).toEqual([
      "pwsh",
      "powershell",
    ]);
    expect(recentCommandsForShell(commands, "bash").map((item) => item.id)).toEqual(["bash"]);
    expect(recentCommandsForShell(commands, "cmd").map((item) => item.id)).toEqual(["cmd"]);
    expect(recentCommandsForShell(commands, "wslDefault").map((item) => item.id)).toEqual(["wsl"]);
  });

  it("历史命令只插入不执行，多行 PowerShell 使用 bracketed paste", () => {
    expect(encodeCommandInsertion("Get-Date", true)).toBe("Get-Date");
    expect(encodeCommandInsertion("Get-Date\nGet-Item\n", true)).toBe(
      "\u001b[200~Get-Date\nGet-Item\u001b[201~",
    );
    expect(encodeCommandInsertion("echo one\necho two", false)).toBe("echo one echo two");
  });
});

describe("命令历史事件", () => {
  const state = (phase: "running" | "finished" | "prompt", command: string | null = null) =>
    ({ type: "shellState", phase, command, cwd: null, exitCode: null } as const);

  it("优先使用 PowerShell 最终命令，缺少完成文本时用宿主捕获的输入，每次只保存一条", () => {
    const commands: string[] = [];
    const record = commandHistoryRecorder("powerShell7", (command) => commands.push(command));
    record(state("running", "Get-D"));
    record(state("finished", "Get-Date"));
    record(state("prompt"));
    record(state("running", "pwd"));
    record(state("prompt"));
    record(state("running", "exit"));
    record({ type: "exited", exitCode: 0 });
    expect(commands).toEqual(["Get-Date", "pwd", "exit"]);
  });

  it.each(["bash", "wslDefault", "cmd"] as const)("%s 只记录宿主确认的命令，不采集交互输出", (shell) => {
    const commands: string[] = [];
    const record = commandHistoryRecorder(shell, (command) => commands.push(command));
    record(state("running", "ls"));
    record({ type: "output", data: "output" });
    record(state("prompt"));
    record(state("running", "pwd"));
    expect(commands).toEqual(["ls", "pwd"]);
  });
});
