import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { TrayChatTask } from "../../lib/ipc/bindings";
import { TrayTaskRow } from "./TrayMenu";

vi.mock("./AppShell", () => ({ useApplyTheme: vi.fn() }));

const task: TrayChatTask = {
  taskId: "run-1", conversationId: "chat-1", title: "检查项目", status: "running",
  model: { modelId: "custom/demo", displayName: "Demo", icon: null, providerIcon: null },
  step: null, subagentIds: [], agent: true, compressing: false, waitingForInput: false,
  approval: false, elapsedSeconds: 64,
};

function row(changes: Partial<TrayChatTask> = {}, pending = false) {
  return renderToStaticMarkup(<TrayTaskRow task={{ ...task, ...changes }}
    busy={false} pending={pending} open={vi.fn()} control={vi.fn()} />);
}

describe("托盘运行任务", () => {
  it("默认只转动模型外圈，显示实际步骤时保留模型与耗时", () => {
    const html = row();
    expect(html).toContain('data-running="true"');
    expect(html).toContain(">D</span>");
    expect(html).toContain("1:04");
    expect(html).not.toMatch(/智能体执行中|正在生成回复|lucide-bot|tray-task__detail/);
    expect(row({ step: "核对字段" })).toContain("核对字段");
    expect(html).toContain('aria-label="暂停任务 检查项目"');
    expect(html).toContain('aria-label="结束任务 检查项目"');
  });

  it("按委派 ID 渲染子智能体头像和对话页一致的颜色", () => {
    const html = row({ subagentIds: ["subagent:" + "1".repeat(64), "subagent:" + "a".repeat(64)] });
    expect(html.match(/class="tray-task__avatar"/g)).toHaveLength(2);
    expect(html).toContain("--ai-chat-subagent-avatar-color-1:#111111");
    expect(html).toContain("--ai-chat-subagent-avatar-color-1:#aaaaaa");
  });

  it.each([[true, "approval", "需要手动授权"], [false, "input", "需要人工输入"]] as const)(
    "区分 %s 授权标记并停止旋转", (approval, kind, label) => {
      const html = row({ approval, waitingForInput: true, step: "进行的步骤" });
      expect(html).toContain('data-attention="' + kind + '"');
      expect(html).toContain(label);
      expect(html).not.toContain("进行的步骤");
      expect(html).toContain('data-running="false"');
      expect(html.match(/disabled=""/g)).toHaveLength(1);
    },
  );

  it("仅 Agent 可暂停，控制请求期间禁用重复操作，暂停后可继续", () => {
    expect(row({ agent: false })).not.toContain("暂停任务");
    expect(row({ agent: false })).toContain("结束任务");
    expect(row({ status: "paused" })).toContain('aria-label="继续任务 检查项目"');
    expect(row({ status: "paused" })).toContain('data-running="false"');
    expect(row({ status: "pausing" })).toContain("正在暂停");
    expect(row({ status: "cancelling" }).match(/disabled=""/g)).toHaveLength(2);
    expect(row({}, true).match(/disabled=""/g)).toHaveLength(2);
  });
});
