/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const processSource = readFileSync(
  new URL("./SshProcessPopover.tsx", import.meta.url),
  "utf8",
);
const statusSource = readFileSync(
  new URL("./SshSessionStatus.tsx", import.meta.url),
  "utf8",
);
const appStyles = readFileSync(
  new URL("../../styles/app.css", import.meta.url),
  "utf8",
);

describe("SSH 进程状态栏菜单", () => {
  it("只在 SSH 状态栏入口打开时读取有界进程列表", () => {
    expect(statusSource).toContain("<SshProcessPopover sessionId={sessionId} />");
    expect(processSource).toContain("const PROCESS_COUNTS = [5, 10, 20] as const;");
    expect(processSource).toContain("commands.listSshProcesses");
    expect(processSource).toContain("enabled: open");
    expect(processSource).toContain("refetchInterval: open ? PROCESS_REFRESH_INTERVAL_MS : false");
  });

  it("支持 CPU 与内存排序并暴露无障碍排序状态", () => {
    expect(processSource).toContain('sortHeading("cpu", "CPU")');
    expect(processSource).toContain('sortHeading("memory", "内存")');
    expect(processSource).toContain("aria-sort=");
    expect(processSource).toContain("current.key === key ? !current.descending : true");
  });

  it("复用统一确认弹窗后才发送终止命令", () => {
    expect(processSource).toContain("<ConfirmDialog");
    expect(processSource).toContain('confirmLabel="终止进程"');
    expect(processSource).toContain("commands.stopSshProcess");
    expect(processSource).toContain('type="button"');
  });

  it("使用现有弹层、表格并匹配终端视觉语义", () => {
    expect(processSource).toContain("<PopoverContent");
    expect(processSource).toContain("<Table");
    expect(processSource).toContain("<Select");
    expect(processSource).not.toContain("SquareTerminal");
    expect(appStyles).toMatch(/\.ssh-process-popover \{[^}]*color: var\(--popover-foreground\);[^}]*background: var\(--popover\);[^}]*font-family: var\(--font-sans\);/s);
    expect(processSource).toContain("ssh-process-popover terminal-scroll-surface");
    expect(appStyles).toContain(".ssh-process-popover__stop");
    expect(appStyles).toMatch(/\.ssh-process-popover__stop \{[^}]*border: 0;[^}]*color: var\(--destructive\);[^}]*background: transparent;/s);
  });
});
