import { describe, expect, it } from "vitest";

import type { RecentTerminalCommand } from "../../lib/ipc/bindings";
import { updateRecentCommands } from "./recent-commands";

describe("最近命令 LRU", () => {
  it("按规范化后的完整文本去重并移到首位", () => {
    const current: RecentTerminalCommand[] = [
      { id: "old", shellKind: "cmd", command: "echo one\r\necho two", usedAt: "1" },
      { id: "keep", shellKind: "powerShell7", command: "Get-Date", usedAt: "0" },
    ];
    const next = updateRecentCommands(current, "powerShell7", "echo one\necho two", "2", "new");
    expect(next.map((item) => item.id)).toEqual(["new", "keep"]);
    expect(next[0]?.command).toBe("echo one\necho two");
  });

  it("最多保留 20 条且保留大小写和内部空白", () => {
    let current: RecentTerminalCommand[] = [];
    for (let index = 0; index < 25; index += 1) {
      current = updateRecentCommands(current, "cmd", `Echo  value ${index}`, `${index}`, `${index}`);
    }
    expect(current).toHaveLength(20);
    expect(current[0]?.command).toBe("Echo  value 24");
  });
});
