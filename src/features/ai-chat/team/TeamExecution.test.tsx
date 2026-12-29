import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { AgentExecution } from "../AgentThinking";
import { TeamExecution } from "./TeamExecution";
import { publicEvidence } from "./team-public-evidence";
import { TeamUsage, deduplicateRequests, usageEntries } from "./TeamUsage";
import type { TeamJob, TeamMember, TeamRequestUsage, TeamRoom, TeamTurn } from "./team-api";

vi.mock("@ant-design/x-markdown", () => ({
  default: ({ children }: { children: string }) => <p>{children}</p>,
}));

const createdAt = "2026-12-28T06:58:17Z";
const member: TeamMember = {
  id: "a", name: "成员姓名", position: "产品经理", avatar: "Emma", role: "群内职责", modelId: "model",
  category: "", style: "自然均衡", customStyle: "", skillIds: null, mcpPluginIds: [],
};
const room: TeamRoom = {
  id: "group", name: "项目组", about: "", avatar: "", generation: 3, version: 1, showNames: false,
  notice: "全部消息", projectId: null, leaderId: "a", memberIds: ["a", "b"], roles: {},
};
function turn(id: string, taskId: string | null, usage: TeamRequestUsage[]): TeamTurn {
  return {
    id, roomId: room.id, generation: room.generation, title: "查阅资料", taskId, usage, createdAt,
    text: "群内消息正文", mode: "dispatch", reason: "", status: "done", summary: "", unread: true,
    jobs: [], mentions: [], materials: [], roster: [member, { ...member, id: "b", position: "设计师" }],
    leaderId: "a", projectId: null, history: [], sourceId: "", planRevision: 1, fileIds: [],
    quoteId: null, quoteFileId: null, legacy: false, requestIds: [], noteError: null,
    contextIds: [], contextRefs: [], previousId: null, paused: false, synthesize: false,
  };
}
const message: TeamJob["attempts"][number] = {
  id: "msg", conversationId: "conversation", role: "assistant", sequence: 1, status: "completed",
  generationKind: "chat", contextCompression: false, attachments: [], webSearch: null,
  usage: { inputTokens: 0, outputTokens: null, contextLimit: null, trimmedTurns: 0 },
  createdAt, updatedAt: "2026-12-28T06:58:18Z", content: "先查📚再核实",
  toolCalls: [{
    id: "tool", name: "execute", arguments: '{"command":"pnpm test","headers":{"authorization":"私密字段"}}',
    textOffsetUtf16: 4, startedAtMs: null, durationMs: 0, status: "failed", output: "exitCode=9\n失败原因",
    changeSummary: { projectOnly: true, added: 2, removed: 1, files: 1, uncounted: 0 },
  }],
};
const job: TeamJob = {
  id: "work", memberId: member.id, goal: "分析资料", status: "done", report: "核实报告", reply: "讨论发言",
  proof: "核实证据", acceptance: "覆盖所有资料", dependsOn: ["depend"], runIds: ["run"], question: null,
  attempts: [message],
};

function execution(attempts: TeamJob["attempts"], changes: Partial<TeamJob> = {}) {
  const client = new QueryClient();
  const work = { ...job, attempts, ...changes };
  const snapshot = { ...turn("turn", "task", []), jobs: [{ ...job, id: "depend", goal: "读取材料" }, work] };
  try {
    return renderToStaticMarkup(<MemoryRouter><QueryClientProvider client={client}>
      <TeamExecution turn={snapshot} job={work} />
    </QueryClientProvider></MemoryRouter>);
  } finally {
    client.clear();
  }
}

describe("执行记录", () => {
  it("已完成的旧报告支持直接复制，Markdown 交付显示文档依据", () => {
    expect(execution([])).toContain("复制报告");
    expect(execution([], { proof: "markdown" })).toContain("Markdown 文档");
    expect(execution([], { status: "failed" })).not.toContain("复制报告");
    expect(execution([], { report: "" })).not.toContain("复制报告");
  });

  it("按 UTF-16 边界穿插公开正文、命令和实际回执，保留零耗时和变更统计", () => {
    const html = execution([message]);
    for (const value of ["覆盖所有资料", "读取材料", "核实报告", "核实证据", "输入 0", "输出 未知",
      "0毫秒", "原始 JSON", "复制 JSON", "复制文本", "失败原因", "新增 2 行", "删除 1 行"]) {
      expect(html).toContain(value);
    }
    expect(html).toMatch(/先查📚[\s\S]+pnpm test[\s\S]+exitCode=9[\s\S]+再核实/);
    expect(html).not.toContain("私密字段");
    expect(html).not.toContain("群内消息正文");
    expect(html).not.toContain("思考过程");
  });

  it("多次尝试保留失败、无回执和重试结果，空记录不虚构进度", () => {
    const html = execution([
      { ...message, id: "earlier", content: "", status: "failed", toolCalls: [], agentFailureMessage: "生成被拒绝" },
      message,
    ]);
    expect(html).toMatch(/第 1 次执行 · 失败[\s\S]*生成被拒绝[\s\S]*未记录正文或工具回执[\s\S]*第 2 次执行 · 已完成/);
    expect(html).not.toContain("本轮已暂停");
    expect(execution([])).toContain("暂无执行回执");
  });

  it("在确定宿主记录的正文位置后隐藏内部 Skill 前缀，不挪动调用位置", () => {
    const html = execution([{
      ...message, content: "$user/scan 后续验证 $user/check",
      toolCalls: message.toolCalls.map(call => ({ ...call, textOffsetUtf16: "$user/scan ".length })),
    }]);
    expect(html).not.toContain("$user/");
    expect(html).toMatch(/scan[\s\S]+pnpm test[\s\S]+后续验证 check/);
  });

  it("普通聊天仍折叠终态执行过程", () => {
    const html = renderToStaticMarkup(<AgentExecution calls={message.toolCalls} status={message.status} content="" />);
    expect(html).toContain("执行过程");
    expect(html).not.toContain("原始 JSON");
  });

  it("树、原文与复制使用同一脱敏结果，保留没有敏感字段的原文", () => {
    const raw = '{ "path": "src/index.ts", "count": 0, "selected": false }';
    expect(publicEvidence(raw)).toEqual({ text: raw, tree: JSON.parse(raw) });
    const { text, tree } = publicEvidence(JSON.stringify({
      a: [{ "X-API-KEY": "私密键", cookie: "私密会话", refreshToken: "私密令牌", reasoning_content: "私密内容" }],
      command: "run --token=私密口令", path: "$user/scan",
    }));
    expect(text).not.toMatch(/私密|\$user\//);
    expect(JSON.parse(text)).toEqual(tree);
    expect(text).toContain("scan");
  });

  it("遮蔽嵌套回执、引用内容、命令参数数组及成对请求头，保留公开值", () => {
    const value = JSON.stringify({
      quoted: JSON.stringify({ headers: { Authorization: "私密授权", "X-API-Key": "私密密钥" } }),
      headers: [{ name: "Cookie", value: "私密会话" }, { name: "x-version", value: "公开版本" }],
      env: { SERVICE_API_KEY: "私密凭据" }, args: ["--password", "私密口令", "--verbose"],
      command: 'test --access-token "私密明文" --verbose',
      report: '日志 {"reasoning_content":"私密内容"}',
      input_tokens: 0, tokenCount: 7, selected: false,
      url: "https://example.invalid/?api_key=私密键值&mode=normal",
      shell: "check --quiet --password 私密参数 --verbose",
    });
    const { text, tree } = publicEvidence(value);
    expect(text).not.toContain("私密");
    expect(tree).toMatchObject({ input_tokens: 0, tokenCount: 7, selected: false });
    expect(text).toContain("公开版本");
    expect(text).toContain("mode=normal");
    expect(text).toContain("--verbose");
    expect(JSON.parse(text)).toEqual(tree);
  });

  it("公开正文、报错、工具标题和破损页不直接呈现凭据", () => {
    const text = "Authorization: Basic 私密凭据\nCookie: sid=私密值; b=私密值\nexitCode=5";
    const html = execution([{
      ...message, content: '引用 {"token":"私密标记"}', agentFailureMessage: text,
      toolCalls: message.toolCalls.map(call => ({ ...call, arguments: '{"command":"pnpm test --token 私密口令"}' })),
    }]);
    expect(html).not.toContain("私密");
    expect(html).toContain("pnpm test");
    expect(html).toContain("exitCode=5");
    expect(publicEvidence('{"client_secret":"私密部分').text).not.toContain("私密");
    expect(publicEvidence("-----BEGIN PRIVATE KEY-----\n私密片段\n-----END PRIVATE KEY-----\n公开正文").text)
      .toMatch(/^【已隐藏】\n公开正文$/);
  });

  it("无效 JSON 和长文本可按原文取回，不吞掉非零退出码", () => {
    const text = "{broken:" + "x".repeat(30_000) + "\nexitCode=7";
    expect(publicEvidence(text)).toEqual({ text, tree: null });
    expect(publicEvidence('{"apiKey":"私密字段",').text).not.toContain("私密字段");
    expect(publicEvidence('{"$user/scan":"ok"}').tree).toEqual({ scan: "ok" });
  });
});

function request(id: string, memberId: string, inputTokens: number, outputTokens: number, cost: number | null): TeamRequestUsage {
  return {
    requestId: id, runId: "run-" + id, memberId, inputTokens, outputTokens, cost,
    currency: cost === null ? null : "测试单位", phase: "work", model: "model", status: "completed", createdAt, elapsedMs: 0,
    ...(cost === null ? {} : { priceVersion: "A18-20261228", priceBasis: "每千输入 1、输出 2 测试单位，适用 2026-12-28" }),
  };
}
const retry = request("r3", "a", 300, 40, 0.38);
const taskOne = [
  turn("failed", "one", [{ ...request("r2", "a", 200, 30, 0.26), status: "failed" }]),
  turn("retry", "one", [retry, retry]),
  turn("replay", "one", [retry, { ...retry, status: "streaming", inputTokens: 1 }]),
];
const child = { ...request("r4", "b", 400, 50, 0.5), parentCallId: "delegate-r4" };
const taskTwo = [turn("agent", "two", [child])];
const shared = [
  turn("chat", null, [{ ...request("r1", "a", 100, 20, 0.14), phase: "chat" }]),
  turn("system", null, [{ ...request("r5", "system", 50, 10, null), phase: "memory" }]),
];
const all = [...shared, ...taskOne, ...taskTwo];

function usage(turns: TeamTurn[], scope: "room" | "task" = "room") {
  return renderToStaticMarkup(<TeamUsage room={room} turns={turns} scope={scope} />);
}

describe("群组与任务用量核账", () => {
  it("步骤与用量按同一物理请求去重，忽略缺少 ID 的记录", () => {
    const started = { ...retry, status: "running", inputTokens: 1, outputTokens: null };
    const complete = { ...retry, inputTokens: 0, outputTokens: 0, cost: 0 };
    const empty = { ...retry, requestId: " " };
    expect(deduplicateRequests([started, complete, complete, started, empty])).toEqual([complete]);
    const sample = turn("same", "one", [started, complete, started, empty]);
    expect(usageEntries([sample], room, "task").rows.map(row => row.request)).toEqual([complete]);
    expect(usage([sample])).toContain("部分历史执行缺少请求明细");
  });

  it.each(["one", "two"])("多任务联合规划挂在首个任务 %s，费用始终只记入群内公共", first => {
    const route = { ...request("shared", "a", 10, 2, 0.014), phase: "sharedRouting" };
    const one = turn("one", "one", [request("w1", "a", 200, 30, 0.26)]);
    const two = turn("two", "two", [request("w2", "b", 400, 50, 0.50)]);
    const turns = first === "one" ? [one, two] : [two, one];
    turns[0]!.usage.unshift(route, { ...route });
    const html = usage(turns);
    expect(html).toContain("群组合计 · 3 次请求");
    expect(html).toContain("输入 610 · 输出 82 Token");
    expect(html).toContain("已知费用小计 0.774 测试单位");
    expect(html).toContain("其中群内公共 · 1 次请求");
    expect(html).toContain("产品经理 · 联合分工");
    expect(usageEntries(turns, room, "room").rows.filter(row => !row.taskId).map(row => row.request))
      .toEqual([route]);
    expect(usage([one], "task")).toContain("输入 200 · 输出 30 Token");
    expect(usage([two], "task")).toContain("输入 400 · 输出 50 Token");
    expect(usage(turns, "task")).not.toContain("联合分工");
    expect(usage(turns, "task")).toContain("已知费用小计 0.76 测试单位");
  });

  it("单项规划归原任务，仅有联合规划时该任务没有已计入的请求", () => {
    const route = { ...request("r1", "a", 10, 0, 0), phase: "routing" };
    const step = turn("one", "one", [route]);
    expect(usage([step], "task")).toContain("产品经理 · 分工");
    expect(usage([step])).not.toContain("其中群内公共");
    const bundle = turn("two", "two", [{ ...route, phase: "sharedRouting" }]);
    expect(usage([bundle], "task")).toContain("暂无实际请求明细");
    expect(usage([bundle])).toContain("其中群内公共 · 1 次请求");
  });

  it("同一请求补页、重复终态和迟到的流式快照只计一次，保留已计费失败与实际重试", () => {
    const html = usage(all);
    expect(html).toContain("群组合计 · 5 次请求");
    expect(html).toContain("输入 1050 · 输出 150 Token");
    expect(html).toContain("已知费用小计 1.28 测试单位，另有 1 笔费用未知");
    expect(html).toContain("输入 150 · 输出 30 Token");
    expect(html).toContain("子代理");
    expect(html).toContain("系统");
    expect(html).not.toMatch(/成员姓名|群内消息正文|群内职责/);
    expect(usage([...shared, ...taskOne], "task")).toContain("输入 500 · 输出 70 Token");
    expect(usage(taskTwo, "task")).toContain("输入 400 · 输出 50 Token");
  });

  it.each([["a", 600, 90], ["b", 400, 50], ["system", 50, 10]] as const)(
    "按成员 ID 核算 %s 的实际输入和输出", (id, input, output) => {
      const rows = usageEntries(all, room, "room").rows.filter(row => row.request.memberId === id);
      expect(rows.reduce((sum, row) => sum + (row.request.inputTokens ?? 0), 0)).toBe(input);
      expect(rows.reduce((sum, row) => sum + (row.request.outputTokens ?? 0), 0)).toBe(output);
    },
  );

  it("呈现宿主记账用途，没有价格凭据时不推算金额", () => {
    const html = usage([turn("phases", "one", ["routing", "work", "reply", "summary"].map(phase => ({
      ...retry, requestId: phase, phase, cost: null, currency: null,
    })))]);
    for (const phase of ["分工", "执行", "发言", "汇总"]) expect(html).toContain("产品经理 · " + phase);
    expect(html).toContain("费用未知");
    expect(html).not.toContain("费用小计");
  });

  it("关闭姓名时只对相同岗位消歧，保留请求时的岗位快照", () => {
    const snapshot = turn("same", "one", [retry, request("other", "b", 30, 0, 0)]);
    const html = usage([{ ...snapshot, roster: [member, { ...member, id: "b", name: "第二位成员" }] }]);
    expect(html).not.toContain("成员姓名");
    expect(html).not.toContain("第二位成员");
    expect(html).toContain("产品经理（2）");
    expect(html).not.toContain('title="成员姓名"');
    const renamed = { ...snapshot, id: "newer", roster: [{ ...member, position: "分析师" }],
      usage: [request("later", "a", 4, 5, null)] };
    const history = usage([snapshot, renamed]);
    expect(history).toContain("产品经理 · 执行");
    expect(history).toContain("分析师 · 执行");
    expect(history).not.toContain("成员姓名");
  });

  it("同名同岗成员回执可分辨，用量元数据不暴露口令", () => {
    const same = turn("same", "one", [retry, {
      ...retry, memberId: "b", requestId: "second", phase: "api_key=私密内容", currency: "password=私密金额",
    }]);
    const html = usage([{ ...same, roster: [member, { ...member, id: "b" }] }]);
    expect(html).toContain("产品经理（2）");
    expect(html).not.toContain("私密");
  });

  it.each([
    ["价格版本", { priceVersion: "" }],
    ["计价依据", { priceBasis: "  " }],
    ["模型", { model: "" }],
    ["币种", { currency: null }],
    ["费用", { cost: null }],
    ["输入用量", { inputTokens: null }],
    ["输出用量", { outputTokens: null }],
  ] as const)("缺少%s时不展示或累计缺乏依据的金额", (_, missing) => {
    const receipt = { ...retry, cost: 77.88, ...missing };
    const html = usage([turn("unpriced", "one", [receipt])]);
    expect(html).toContain("费用未知");
    expect(html).not.toMatch(/77\.88|已知费用小计/);
    const mixed = usage([turn("mixed", "one", [receipt, child])]);
    expect(mixed).toContain("已知费用小计 0.5 测试单位，另有 1 笔费用未知");
  });

  it("五笔回执后增加没有用量的失败调用，已知小计不改变", () => {
    const missing = { ...request("r6", "a", 0, 0, null), status: "failed", inputTokens: null, outputTokens: null };
    const html = usage([...all, turn("r6", "one", [missing])]);
    expect(html).toContain("群组合计 · 6 次请求");
    expect(html).toContain("输入 1050（部分未知） · 输出 150（部分未知）");
    expect(html).toContain("已知费用小计 1.28 测试单位，另有 2 笔费用未知");
    expect(usage([turn("missing", "one", [missing])])).toContain("输入 未知 · 输出 未知 Token");
  });

  it("宿主归一输入已含缓存，显式零和未知缓存分别保留", () => {
    const cached = { ...request("cached", "a", 100, 20, 0.14), cacheReadTokens: 20, cacheCreationTokens: 10 };
    const zero = { ...request("zero", "b", 0, 0, 0), cacheReadTokens: 0, cacheCreationTokens: 0 };
    const html = usage([turn("mixed", null, [cached, zero, retry])]);
    expect(html).toContain("输入 400 · 输出 60 Token");
    expect(html).toContain("缓存读取 20（部分未知） · 写入 10（部分未知）");
    expect(html).toContain("已知费用小计 0.52 测试单位");
  });

  it("有些运行缺少用量时保持提示，前一版本已登记的继承步骤不误报", () => {
    const initial = { ...turn("earlier", "one", [retry]), jobs: [{ ...job, runIds: [retry.runId] }] };
    const later = { ...turn("later", "one", []), jobs: initial.jobs };
    expect(usage([initial, later])).not.toContain("部分历史执行缺少请求明细");
    const gap = { ...initial, jobs: [{ ...job, runIds: [retry.runId, "missing"] }] };
    expect(usage([gap])).toContain("部分历史执行缺少请求明细");
  });

  it("显式零保留、缺失计量部分未知、不同币种分列", () => {
    const html = usage([turn("partial", null, [
      request("zero", "a", 0, 0, 0), { ...retry, currency: "USD" },
      { ...retry, status: "failed", requestId: "missing", cost: null, inputTokens: null, outputTokens: null },
    ])]);
    expect(html).toContain("输入 300（部分未知） · 输出 40（部分未知）");
    expect(html).toContain("0 测试单位 · 0.38 USD");
    expect(html).toContain("输入 0 · 输出 0 Token");
  });

  it("多页小额请求和科学计数额按币种累加，避免浮点尾数和分以下金额丢失", () => {
    const many = Array.from({ length: 3000 }, (_, i) => request("cent-" + i, "a", 1, 1, 0.01));
    const html = usage([turn("many", "one", [...many, request("small", "a", 1, 1, 1e-7)])]);
    expect(html).toContain("已知费用小计 30.0000001 测试单位");
    expect(html).toContain("3001 次请求");
    expect(html).toContain("1 / 301");
  });

  it("禁止借统计读取旧代次、其他群组或项目，缺明细不能靠消息用量估算", () => {
    const legacy = { ...turn("unknown", "one", []), jobs: [job], legacy: true };
    const html = usage([legacy, { ...legacy, generation: 2, usage: [retry] },
      { ...legacy, roomId: "other", usage: [retry] }, { ...legacy, projectId: "other", usage: [retry] }]);
    expect(html).toContain("暂无实际请求明细，Token 和费用未知");
    expect(html).not.toContain("输入 300");
    expect(usage([legacy, ...taskTwo])).toContain("部分历史执行缺少请求明细");
  });
});
