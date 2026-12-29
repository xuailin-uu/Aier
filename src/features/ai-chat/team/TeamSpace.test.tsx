import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { taskCompletionDestination } from "../../../lib/task-completion-navigation";
import { commitTrayRoute, navigateTrayRoute, settleTrayRoute } from "../../../lib/tray-navigation";
import type { TeamMessage, TeamRoom, TeamState, TeamTurn } from "./team-api";
import TeamSpace, { roomAttention } from "./TeamSpace";

const hooks = vi.hoisted(() => ({
  effect: vi.fn<(setup: () => void | (() => void)) => void>(),
  location: { pathname: "/ai/chat", key: "click", search: "", state: { trayActivation: "activation" } },
  refresh: vi.fn<() => Promise<TeamState>>(),
  select: vi.fn(), info: vi.fn(), error: vi.fn(), cached: undefined as TeamState | undefined,
}));
vi.mock("react", async original => ({ ...await original<typeof import("react")>(), useEffect: hooks.effect }));
vi.mock("react-router-dom", () => ({ useLocation: () => hooks.location }));
vi.mock("sonner", () => ({ toast: { info: hooks.info, error: hooks.error } }));
vi.mock("../chat-view", () => ({ useChatOwner: () => {} }));
vi.mock("../../../lib/workspace-resources", () => ({
  useWorkspaceVisible: () => true, usePageValue: () => [null, hooks.select],
}));
vi.mock("../../../components/shell/use-status-bar-targets", () => ({ useStatusBarTargets: () => null }));
vi.mock("./team-api", () => ({ useTeam: () => ({ data: hooks.cached, refresh: hooks.refresh }) }));
vi.mock("./TeamRoomWindow", () => ({ TeamRoomWindow: () => null }));
vi.mock("./TeamDirectory", () => ({ Portrait: () => null, RoomEditor: () => null, TeamDirectory: () => null }));

const room: TeamRoom = {
  id: "room", name: "工作组", roles: {}, about: "", memberIds: ["a"], avatar: "", leaderId: "a",
  projectId: "project", showNames: true, notice: "全部消息", generation: 0, version: 1,
};
const turn: TeamTurn = {
  id: "turn", roomId: room.id, generation: 0, projectId: room.projectId, text: "核对数据", mode: "dispatch",
  reason: "", title: "复核", status: "done", summary: "完成", createdAt: "", unread: true,
  mentions: [], materials: [], leaderId: "a", history: [], sourceId: "source", taskId: "task", planRevision: 1,
  fileIds: [], quoteId: null, quoteFileId: null, legacy: false, requestIds: [], noteError: null, contextIds: [],
  contextRefs: [], usage: [], previousId: null, paused: false, synthesize: false, roster: [],
  jobs: [{ id: "job", memberId: "a", status: "done", goal: "核查", report: "已核实", reply: "已核实",
    proof: "text", acceptance: "验证", dependsOn: [], runIds: [], attempts: [], question: null }],
};
const message: TeamMessage = {
  id: "reply", roomId: room.id, turnId: turn.id, generation: 0, seq: 2, body: "已核实", runId: "run",
  author: { id: "a", name: "小满", avatar: "", position: "审阅" }, createdAt: "", quoteId: null, quoteFileId: null,
  mentions: [], fileIds: [], taskIds: ["task"], targetIds: [], unread: true, legacy: false, receipts: [],
};

function snapshot(overrides?: Partial<TeamState>): TeamState {
  return { rooms: [room], members: [], categories: [], turns: [turn], revision: 3, messages: [message],
    files: [], schemaVersion: 2, notes: [], ...overrides };
}

function click(messageId = "reply", taskId: string | null = "task") {
  const path = taskCompletionDestination({ kind: "team", roomId: room.id, generation: 0, messageId, taskId });
  hooks.location.search = path.slice(path.indexOf("?"));
  const done = navigateTrayRoute("activation", path, () => {});
  commitTrayRoute(hooks.location.key, path);
  return done;
}

function mount() {
  hooks.effect.mockClear();
  renderToStaticMarkup(<TeamSpace models={[]} projects={[]} positions={{ teamPosition: null, creations: null }}
    drafts={new Map()} mount={null} view="rooms" onView={() => {}} />);
  const setups = hooks.effect.mock.calls.map(([setup]) => setup);
  return () => {
    const cleanups = setups.map(setup => setup());
    return () => cleanups.forEach(cleanup => cleanup?.());
  };
}

beforeEach(() => {
  hooks.cached = snapshot();
  hooks.refresh.mockReset().mockResolvedValue(snapshot());
  hooks.location.search = "";
});
afterEach(() => {
  settleTrayRoute();
  vi.clearAllMocks();
});

it("单次点击重新取得授权快照，旧缓存缺失的回复可以定位，重挂载不重放", async () => {
  hooks.cached = snapshot({ messages: [] });
  const done = click();
  const setup = mount();
  setup()();
  setup();
  await done;
  expect(hooks.select).toHaveBeenCalledExactlyOnceWith("room");
  expect(hooks.info).not.toHaveBeenCalled();
  mount()();
  expect(hooks.refresh).toHaveBeenCalledTimes(1);
  expect(hooks.select).toHaveBeenCalledTimes(1);
});

it.each([
  ["其他任务", snapshot({ turns: [{ ...turn, id: "other", sourceId: "second" }] })],
  ["未绑定消息", snapshot({ messages: [{ ...message, taskIds: ["other"] }] })],
  ["项目已改变", snapshot({ rooms: [{ ...room, projectId: "other" }] })],
  ["切换代次", snapshot({ rooms: [{ ...room, generation: 1 }] })],
  ["其他群", snapshot({ messages: [{ ...message, roomId: "other" }] })],
  ["旧消息", snapshot({ messages: [{ ...message, legacy: true }] })],
  ["旧任务", snapshot({ turns: [{ ...turn, legacy: true }] })],
  ["群已删除", snapshot({ rooms: [] })],
] as const)("权威快照显示%s时不选择群或任务", async (_, data) => {
  hooks.refresh.mockResolvedValue(data);
  const done = click();
  mount()();
  await done;
  expect(hooks.select).not.toHaveBeenCalled();
  expect(hooks.info).toHaveBeenCalledOnce();
  expect(hooks.error).not.toHaveBeenCalled();
});

it("允许一条用户来源关联多个独立任务", async () => {
  hooks.refresh.mockResolvedValue(snapshot({
    turns: [{ ...turn, id: "first", taskId: "first" }, turn],
    messages: [{ ...message, id: "source", author: null, turnId: "first", taskIds: ["first", "task"] }],
  }));
  const done = click("source");
  mount()();
  await done;
  expect(hooks.select).toHaveBeenCalledExactlyOnceWith("room");
});

it("无任务的成员消息也要校验来源项目", async () => {
  hooks.refresh.mockResolvedValue(snapshot({ turns: [{ ...turn, taskId: null, projectId: "other" }] }));
  const done = click("reply", null);
  mount()();
  await done;
  expect(hooks.select).not.toHaveBeenCalled();
  expect(hooks.info).toHaveBeenCalledOnce();
});

it("读取失败单独告警，不能把旧缓存当作当前授权或报告消息已失效", async () => {
  hooks.refresh.mockRejectedValue(new Error("读取失败"));
  const done = click();
  mount()();
  await done;
  expect(hooks.select).not.toHaveBeenCalled();
  expect(hooks.error).toHaveBeenCalledOnce();
  expect(hooks.info).not.toHaveBeenCalled();
});

it("刷新期间用户已导航到另一页时不切群，旧历史再次挂载也不重放", async () => {
  let finish!: (state: TeamState) => void;
  hooks.refresh.mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  const done = click();
  const unmount = mount()();
  commitTrayRoute("new", "/dashboard");
  unmount();
  await done;
  finish(snapshot());
  await Promise.resolve();
  mount()();
  expect(hooks.select).not.toHaveBeenCalled();
  expect(hooks.refresh).toHaveBeenCalledTimes(1);
});

it("普通挂载与无待处理点击的历史不触发额外请求或跳转", () => {
  mount()();
  hooks.location.search = "?notificationTeam=room&notificationGeneration=0&notificationMessage=reply";
  mount()();
  expect(hooks.refresh).not.toHaveBeenCalled();
  expect(hooks.select).not.toHaveBeenCalled();
});

it("订阅视图追上已验证版本才消费定位，切群或改变代次后不再消费", () => {
  const target = { roomId: room.id, generation: 0, messageId: message.id, taskId: turn.taskId, revision: 4 };
  expect(roomAttention(room, 3, target)).toBeUndefined();
  expect(roomAttention(room, 4, target)).toBe(target);
  expect(roomAttention(room, 5, target)).toBe(target);
  expect(roomAttention({ ...room, id: "other" }, 5, target)).toBeUndefined();
  expect(roomAttention({ ...room, generation: 1 }, 5, target)).toBeUndefined();
});

it("没有任务的真实成员回复也可打开，允许消息 ID 包含保留字符", async () => {
  const id = "回复 & #1";
  hooks.refresh.mockResolvedValue(snapshot({
    messages: [{ ...message, id, taskIds: [] }],
    turns: [{ ...turn, mode: "reply", taskId: null, planRevision: 0 }],
  }));
  const done = click(id, null);
  mount()();
  await done;
  expect(hooks.select).toHaveBeenCalledExactlyOnceWith("room");
  expect(hooks.info).not.toHaveBeenCalled();
});

it("点击后用户离开群视图，即使路由地址相同也不覆盖当前页面", async () => {
  const done = click();
  const unmount = mount()();
  unmount();
  await done;
  expect(hooks.select).not.toHaveBeenCalled();
  expect(hooks.info).not.toHaveBeenCalled();
  expect(hooks.error).not.toHaveBeenCalled();
  mount()();
  expect(hooks.refresh).toHaveBeenCalledTimes(1);
});
