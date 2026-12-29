import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { ReadReceipt } from "./TeamHistory";
import { menuPlacement } from "./TeamMessageActions";
import { jobUsage, taskList } from "./TeamTasks";
import { mentionLabel } from "./TeamComposer";
import { isExecuting, readSummary, replyIssues, replyProgress, taskAnchors, taskVersions, timeAnchors } from "./team-view";
import type { TeamJob, TeamMessage, TeamTurn } from "./team-api";

const roster = ["a", "b", "c"].map(id => ({
  id, name: "成员" + id, role: "检查完整的资料，不可在提及菜单中显示", category: "", modelId: "m",
  position: id === "a" ? "协调员" : "审核员", style: "自然均衡", customStyle: "", avatar: "", skillIds: null, mcpPluginIds: null,
}));

function job(memberId: string, status: string): TeamJob {
  return {
    id: memberId, memberId, status, goal: "核查资料", report: "内部明细" + memberId, reply: "已核实。",
    proof: "text", acceptance: "核实来源", dependsOn: [], runIds: [], attempts: [], question: null,
  };
}

function turn(values: Partial<TeamTurn> = {}): TeamTurn {
  const base = {
    id: "turn", roomId: "room", text: "核对数据", mode: "dispatch", reason: "任务分工", title: "数据复核",
    status: "partial", summary: "仍需协调", createdAt: "2026-12-16T00:00:00Z", unread: true,
    mentions: [], materials: [], leaderId: "a", projectId: null, history: [], sourceId: "m",
    jobs: [job("a", "done"), job("b", "failed"), job("c", "blocked")], generation: 0, taskId: "t", planRevision: 1,
    fileIds: [], quoteId: null, quoteFileId: null, legacy: false, requestIds: [], noteError: null, contextIds: [],
    contextRefs: [], usage: [], previousId: null, paused: false, synthesize: false, roster,
  };
  return { ...base, ...values };
}
it("无任务的路由和发言错误可按原消息查看，保留真实已读状态且气泡不携带内部摘要", () => {
  const issue = replyIssues([
    turn({ taskId: null, mode: "", status: "failed", summary: "分工对象不在本群", jobs: [] }),
    turn({ taskId: null, mode: "reply", status: "partial", summary: "已验收 1/2",
      jobs: [job("a", "done"), { ...job("b", "failed"), report: "没有收到成员回复" }] }),
    turn({ taskId: null, mode: "reply", status: "cancelled" }),
    turn({ sourceId: "work" }),
    turn({ sourceId: "legacy", taskId: null, legacy: true, status: "interrupted" }),
  ]);
  expect([...issue]).toEqual([["m", "分工对象不在本群\n没有收到成员回复"]]);
  const rejected = turn({ taskId: null, status: "failed", jobs: [], summary: "服务拒绝请求\nAuthorization: Bearer dummy-value" });
  expect(replyIssues([rejected]).get("m")).toBe("服务拒绝请求\nAuthorization: 【已隐藏】");
  const html = renderToStaticMarkup(<ReadReceipt message={message("m")} turn={turn()} showNames issue={issue.get("m")} />);
  expect(html).toContain("阅读情况 0/2，回复异常");
  expect(html).toContain("team-send-failed");
  expect(html).not.toContain("已验收");
  expect(html).not.toContain("内部明细");
  expect(html).not.toContain("没有收到成员回复");
});

function message(id: string, createdAt = "2026-12-16T00:00:00Z"): TeamMessage {
  return {
    id, roomId: "room", turnId: "turn", runId: null, generation: 0, seq: 1, body: "干得不错", author: null,
    createdAt, quoteId: null, quoteFileId: null, mentions: [], fileIds: [], taskIds: [], targetIds: ["a", "b"],
    unread: false, legacy: false, receipts: [],
  };
}
it("只有有效计划计为工作，同一任务修订不增加分母，重试保留历次步骤", () => {
  const updated = turn({ planRevision: 2, id: "revision", previousId: "turn" });
  const tasks = taskVersions([turn(), updated, turn({ id: "again", taskId: "again", planRevision: 0 })]);
  expect(tasks).toEqual([updated]);
  expect(tasks[0]?.jobs.filter(j => j.status === "done")).toHaveLength(1);
  expect(tasks[0]?.jobs).toHaveLength(3);
  expect(jobUsage(updated, updated.jobs[0]!)).toBeNull();
});
it("普通回复、失败路由、澄清与讨论均从任务列表排除", () => {
  const turns = ["reply", "discuss", "clarify", "failed"].map(mode => turn({ mode, taskId: null }));
  expect(taskVersions(turns)).toHaveLength(0);
  expect(taskVersions([turn({ jobs: [] })])).toHaveLength(0);
});
it("同时按任务名、步骤和状态查找，找不到时不选中旧记录", () => {
  const tasks = [turn(), turn({ id: "closed", status: "done", title: "首屏", jobs: [job("c", "done")] })];
  expect(taskList(tasks, "核查", "部分完成")).toEqual([tasks[0]]);
  expect(taskList(tasks, "首屏", "已完成")).toEqual([tasks[1]]);
  expect(taskList(tasks, "没有", "")).toEqual([]);
  expect(taskList(tasks, "", "")).toEqual(tasks);
});
it("已读按原目标去重，零目标不能全读，不再渲染接单和确认操作", () => {
  const m = message("m");
  expect(readSummary({ ...m, targetIds: [] }).complete).toBe(false);
  const user = (memberId: string) => ({ memberId, at: m.createdAt, requestId: memberId });
  m.receipts = [user("a"), user("a"), user("c")];
  const html = renderToStaticMarkup(<ReadReceipt message={m} turn={turn()} showNames />);
  expect(readSummary(m)).toEqual({ count: 1, total: 2, complete: false });
  expect(html).toContain("阅读情况 1/2");
  expect(html).toContain("<span>1</span>");
  for (const old of ["补充说明", "接单", "确认接收", "重试任务", "内部明细"]) expect(html).not.toContain(old);
  m.receipts.push(user("b"));
  expect(renderToStaticMarkup(<ReadReceipt message={m} showNames={false} />)).toContain("team-read-all");
});
it("消息时间采用上一处可见时间，五分钟整、跨日和逆序均生成锚点", () => {
  const messages = ["00:00:00", "00:04:59", "00:05:00", "00:05:01", "00:02:00"].map((time, i) => message(String(i), "2026-12-16T" + time));
  messages.push(message("5", "2026-12-17T00:02:01"));
  const marks = timeAnchors(messages);
  expect([...marks.stamps]).toEqual(["0", "2", "4", "5"]);
  expect([...marks.days]).toEqual(["0", "5"]);
});
it("提及优先岗位，同岗附加序号，职责不外露", () => {
  expect(mentionLabel(roster[0]!, roster)).toBe("@协调员");
  expect(mentionLabel(roster[1]!, roster)).toBe("@审核员（1）");
  expect(mentionLabel({ ...roster[0]!, position: "" }, [])).toBe("@未设置岗位");
});
it("气泡菜单避开整行、目标片段，空间不足时优先选侧面，最后可内部滚动", () => {
  const bounds = { left: 0, top: 0, right: 500, bottom: 400 };
  const source = { left: 50, top: 50, right: 300, bottom: 90 };
  expect(menuPlacement(source, { ...source, bottom: 140 }, bounds, false)).toEqual({ side: "bottom", offset: 57 });
  expect(menuPlacement({ ...source, top: 350, bottom: 399 }, { ...source, top: 333, bottom: 399 }, bounds, false)).toEqual({ side: "top", offset: 24 });
  expect(menuPlacement(source, bounds, bounds, true).side).toBe("bottom");
  expect(menuPlacement({ ...source, bottom: 375 }, bounds, bounds, true).side).toBe("right");
  expect(menuPlacement({ ...source, left: 200, right: 499, bottom: 375 }, bounds, bounds, true).side).toBe("left");
  expect(menuPlacement(bounds, bounds, bounds, true).inset).toBeGreaterThan(8.5);
  const tall = { ...bounds, top: -2000, bottom: 3000 };
  const anchor = menuPlacement(tall, tall, bounds, false).inset;
  expect(tall.top + (anchor ?? 0)).toBeGreaterThan(bounds.top + 8.5);
});


it("同一轮每项工作只显示一个入口，成员回复后从原消息迁移，后续修订仍独立定位", () => {
  const question = { ...message("request"), taskIds: ["t", "second"] };
  const reply = { ...message("reply"), taskIds: ["t"], author: roster[0]! };
  const revised = { ...message("edit"), turnId: "v2", taskIds: ["t"] };
  expect(taskAnchors([question]).get("turn:t")).toBe("request");
  expect([...taskAnchors([question, reply, revised])]).toEqual([
    ["turn:t", "reply"], ["turn:second", "request"], ["v2:t", "edit"],
  ]);
});

it("分派只认宿主确认的规划人，未分派时保留中性状态，不改阅读回执", () => {
  const pending = turn({ status: "planning", mode: "", taskId: null, jobs: [] });
  const source = message("m");
  expect(replyProgress([pending], true).get("m")?.[0]).toMatchObject({ member: undefined, text: "正在分派…" });
  const started = { ...pending, plannerId: "b", status: "running" };
  expect(replyProgress([started], false, [source]).get("m")?.[0]).toMatchObject({
    member: roster[1], position: "审核员（1）", text: "收到，我先看看。",
  });
  expect(readSummary(source)).toEqual({ total: 2, count: 0, complete: false });
});

it("处理提示按原消息合并分支，只列正在回复的成员，分开同岗成员", () => {
  const first = turn({ status: "running", mode: "reply", taskId: null, jobs: [job("a", "done"), job("b", "running")] });
  const second = { ...first, id: "second", jobs: [job("c", "running")] };
  const another = { ...first, id: "third", sourceId: "other", status: "queued", jobs: [job("a", "queued")] };
  const progress = replyProgress([first, second, another], false);
  expect(progress.get("m")?.map(row => [row.position, row.text])).toEqual([
    ["审核员（1）", "正在回复…"], ["审核员（2）", "正在回复…"],
  ]);
  expect(progress.get("other")?.[0]).toMatchObject({ position: "协调员", text: "准备回复…" });
  expect(replyProgress([{ ...first, legacy: true }], true).size).toBe(0);
  for (const status of ["cancelled", "cancelling", "paused", "pausing", "done", "clarify", "superseded"]) {
    expect(replyProgress([{ ...first, status }], true).size).toBe(0);
  }
});

it("工作只展示最新修订的实时步骤，一个入口随回复迁移，汇总切换到负责成员", () => {
  const old = turn();
  const revision = turn({ status: "running", id: "v2", planRevision: 2, jobs: [
    job("a", "done"), { ...job("b", "running"), goal: "请成员a复核，token=private" },
    job("c", "queued"),
  ] });
  const reply = { ...message("latest"), turnId: revision.id, author: roster[0]!, taskIds: ["t"] };
  const progress = replyProgress([old, revision], false, [reply]);
  expect(progress.size).toBe(1);
  expect(progress.get("latest")).toMatchObject([{
    member: roster[1], detail: "请协调员复核，token=【已隐藏】", task: revision,
  }]);
  expect(replyProgress([{ ...revision, status: "summarizing" }], true).get("m")?.[0]).toMatchObject({
    member: roster[0], text: "正在整理大家的结果。",
  });
});

it("仅将未送达的具体失败反馈给用户，不复制被阻塞步骤或内部总结", () => {
  const failed = turn({ jobs: [
    { ...job("b", "failed"), runIds: ["run"], reply: "", report: "工具并发顺序无效" }, job("a", "blocked"),
  ] });
  expect(replyProgress([failed], true).get("m")).toMatchObject([{
    member: roster[1], detail: "工具并发顺序无效", task: failed,
  }]);
  const reply = { ...message("reply"), runId: "run", author: roster[1]! };
  expect(replyProgress([failed], true, [reply]).size).toBe(0);
});

it("宿主送达后以单勾等待实际阅读回执，无目标时不读出零分之零", () => {
  const pending = { ...message("m"), targetIds: [] };
  const html = renderToStaticMarkup(<ReadReceipt message={pending} showNames />);
  expect(html).toContain('aria-label="暂无阅读记录"');
  expect(html).not.toContain("0/0");
  expect(html).toContain("team-delivered");
  expect(html).toContain("已送达，暂无阅读记录");
  const assigned = message("assigned");
  const render = (issue?: string) => renderToStaticMarkup(<ReadReceipt message={assigned} showNames issue={issue} />);
  expect(render()).toContain("team-delivered");
  expect(render("未完成")).not.toContain("team-delivered");
  assigned.receipts.push({ memberId: "a", at: assigned.createdAt, requestId: "one" });
  expect(render()).not.toContain("team-delivered");
  expect(render()).toContain("阅读情况 1/2");
  expect(html).not.toContain("team-read-all");
});

it("历史缺证显示未知，成功恢复阅读凭证后显示真实人数和全读图标", () => {
  const old = { ...message("m"), legacy: true };
  const render = () => renderToStaticMarkup(<ReadReceipt message={old} showNames />);
  expect(render()).toContain("历史阅读状态未知");
  expect(render()).not.toContain("阅读情况 0/");
  old.receipts.push({ memberId: "a", at: old.createdAt, requestId: "one" });
  expect(render()).toContain("阅读情况 1/2");
  old.receipts.push({ memberId: "b", at: old.createdAt, requestId: "two" });
  expect(render()).toContain("team-read-all");
});

it("真实执行统计与执行中筛选一致，排除等待、暂停、已替代版本和普通回复", () => {
  const work = turn({ status: "running", jobs: [job("a", "running")] });
  const summary = turn({ status: "summarizing", id: "summarize", taskId: "summary" });
  const pending = ["waiting", "queued", "paused", "pausing", "cancelling", "done"].map(status =>
    turn({ status, id: status, taskId: status, jobs: [job("a", status)] }));
  const replaced = { ...work, id: "old", taskId: "revised" };
  const tasks = taskVersions([work, summary, ...pending, replaced,
    { ...replaced, id: "new", planRevision: 2, status: "paused" },
    { ...work, id: "plain", taskId: null, mode: "reply" },
  ]);
  expect(tasks.filter(isExecuting)).toEqual([work, summary]);
  expect(taskList(tasks, "", "执行中")).toEqual([work, summary]);
  expect(taskList(tasks, "", "等待中").map(t => t.id)).toContain("waiting");
  expect(isExecuting({ ...work, paused: true })).toBe(false);
  expect(isExecuting({ ...work, jobs: [job("a", "waiting")] })).toBe(false);
  expect(isExecuting({ ...work, legacy: true })).toBe(false);
});
