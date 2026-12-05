import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { AgentQuestionBatch } from "../../lib/ipc/bindings";
import { AgentQuestionPanel } from "./AgentQuestionPanel";

function render(batch: Partial<AgentQuestionBatch> = {}) {
  const options = [
    { label: "原理", description: "理解模型如何预测下一个词" },
    { label: "实践", description: "编写自己的第一个应用" },
  ];
  const questions = ["学习用途？", "目前的基础？", "预期成果？"].map(question => ({
    question, options, recommendedIndex: 1,
  }));
  const form = { id: "interview", questions, answers: [null, null, null], expiresAtMs: Date.now() + 60_000, ...batch };
  return renderToStaticMarkup(<AgentQuestionPanel batch={form} onAnswer={async () => {}} />);
}

it("三题访谈在同一张卡上展示当前题、推荐选项、释义和操作", () => {
  const html = render();
  for (const item of ["学习用途？", "实践</strong><small>推荐", "编写自己的第一个应用", "自定义回答", "跳过", "下一题", "下一步"]) {
    expect(html).toContain(item);
  }
  expect(html).not.toContain("目前的基础？");
});

it("重连显示第一道未确认题，原截止时间已到时收起", () => {
  expect(render({ answers: [{ choice: 0 }, null, null] })).toContain("目前的基础？");
  expect(render({ expiresAtMs: Date.now() - 1 })).toBe("");
});

it("Windows 确认默认显示影响和两个直接操作，原始命令折叠", () => {
  const html = render({
    questions: [{ question: "允许重启 Windows 服务「Spooler」吗？该服务会短暂中断。",
      options: [{ label: "允许这项操作", description: "相同操作复用结果。" }, { label: "拒绝", description: "跳过" }],
      recommendedIndex: 1 }],
    answers: [null],
    commandDetails: "Restart-Service -Name Spooler",
  });
  for (const label of ["操作确认", "该服务会短暂中断", "查看操作详情", "允许这项操作", "拒绝"]) {
    expect(html).toContain(label);
  }
  expect(html).toContain('aria-expanded="false"');
  for (const label of ["Restart-Service", "提交", "自定义回答"]) expect(html).not.toContain(label);
});

it("设备授权展示原图和显式确认，过期后移除二维码", () => {
  const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4AWJiaGD4DwAAAP//y74BWwAAAAZJREFUAwACjgGC7W1GIgAAAABJRU5ErkJggg==";
  const batch = {
    questions: [{
      question: "使用抖音扫一扫完成登录",
      options: [
        { label: "已扫码，检查结果", description: "核对本次授权" },
        { label: "取消登录", description: "结束授权等待" },
      ],
      recommendedIndex: 1,
    }],
    answers: [null],
    authorizationImage: png,
  };
  const html = render(batch);
  expect(html).toContain("data:image/png;base64," + png);
  expect(html).toContain('alt="设备授权登录二维码"');
  expect(html).toContain("已扫码，检查结果");
  expect(html).not.toContain("采用推荐项");
  expect(render({ ...batch, expiresAtMs: Date.now() - 1 })).toBe("");
});
