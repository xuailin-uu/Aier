import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { toast } from "sonner";
import { commands, type TerminalEntryProgress } from "../../lib/ipc/bindings";
import { EntryTransfers, openDownloadFolder, transferPaths } from "./entry-transfers";

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {
    constructor(readonly onmessage: (progress: TerminalEntryProgress) => void) {}
  },
}));
vi.mock("../../lib/ipc/bindings", () => ({
  commands: { revealEntry: vi.fn(), controlTerminalEntry: vi.fn(), transferTerminalEntry: vi.fn() },
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), warning: vi.fn() } }));

const start = vi.mocked(commands.transferTerminalEntry);
const control = vi.mocked(commands.controlTerminalEntry);
const file = {
  name: "文档.zip", localPath: "D:\\1\\文档.zip", localRef: "local", remotePath: "/srv", upload: true, isDirectory: false, sizeBytes: 100,
};
const done = { status: "ok", data: { doneBytes: 101, outputPath: "/srv/文档.zip" } } as const;
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

describe("终端文件传输队列", () => {
  beforeEach(() => {
    control.mockResolvedValue({ status: "ok", data: null });
    start.mockImplementation(() => new Promise(() => {}));
  });
  afterEach(() => vi.resetAllMocks());

  it("上传路径只在界面展示，重名时详情采用宿主实际输出", async () => {
    const queue = new EntryTransfers();
    start.mockResolvedValueOnce({ ...done, data: { ...done.data, outputPath: "/srv/文档 (1).zip" } });
    queue.enqueue("s", "主机", file);
    const job = queue.snapshot()[0]!;
    expect(start.mock.calls[0]![0]).not.toHaveProperty("localPath");
    expect(transferPaths(job)).toEqual({ local: file.localPath, remote: "/srv/文档.zip" });
    await tick();
    expect(transferPaths(job).remote).toBe("/srv/文档 (1).zip");
    await openDownloadFolder(job);
    expect(commands.revealEntry).not.toHaveBeenCalled();
  });

  it("完成下载才能按原始目录引用打开文件夹，重名后显示实际落盘路径", async () => {
    const queue = new EntryTransfers();
    const target = "D:\\下载\\文档 (1).zip";
    start.mockResolvedValueOnce({ ...done, data: { ...done.data, outputPath: target } });
    queue.enqueue("s", "主机", { ...file, upload: false, localPath: "D:\\下载", remotePath: "/文档.zip" });
    const job = queue.snapshot()[0]!;
    expect(transferPaths(job).local).toBe("D:\\下载\\文档.zip");
    await openDownloadFolder(job);
    expect(commands.revealEntry).not.toHaveBeenCalled();
    await tick();
    expect(transferPaths(job)).toEqual({ local: target, remote: "/文档.zip" });
    vi.mocked(commands.revealEntry).mockResolvedValueOnce({ status: "ok", data: { ok: true } });
    await openDownloadFolder(job);
    expect(commands.revealEntry).toHaveBeenCalledWith({ entryRef: "local", openDirectory: true });
    vi.mocked(commands.revealEntry).mockRejectedValueOnce(new Error("目录失效"));
    await openDownloadFolder(job);
    expect(toast.error).toHaveBeenCalledWith("无法打开下载文件夹", { description: "目录失效" });
    expect(job.phase).toBe("completed");
  });

  it.each([
    ["ssh.transfer_cancelled", "cancelled", undefined],
    ["ssh.transfer_cancelled_cleanup_pending", "cancelled", "待检查"],
    ["ssh.transfer_partial", "failed", "待检查"],
    ["ssh.transfer_timeout", "failed", "待检查"],
  ])("中途取消后按宿主终态 %s 分组，不吞掉真正的失败", async (code, phase, detail) => {
    const queue = new EntryTransfers();
    start.mockResolvedValueOnce({
      status: "error", error: { code: code!, message: "待检查", retryable: false, requestId: "test", field: null },
    });
    queue.enqueue("s", "A", file);
    const job = queue.snapshot()[0]!;
    start.mock.calls[0]![1].onmessage({ doneBytes: 40, totalBytes: 100 });
    queue.control(job, "cancel");
    await tick();
    expect(job.phase).toBe(phase);
    expect(job.detail).toBe(detail);
    expect(job.done).toBe(40);
    expect(queue.activeCount()).toBe(0);
    expect(toast.error).toHaveBeenCalledTimes(phase === "failed" ? 1 : 0);
  });

  it("同一连接顺序发送，其他连接可同时传输，终态采用宿主回执", async () => {
    const queue = new EntryTransfers();
    start.mockResolvedValueOnce(done);
    queue.enqueue("s1", "A", file);
    queue.enqueue("s1", "A", { ...file, localRef: "next" });
    queue.enqueue("s2", "B", file);
    expect(start.mock.calls.map(([request]) => request.sessionId)).toEqual(["s1", "s2"]);
    const channel = start.mock.calls[0]![1];
    channel.onmessage({ doneBytes: 20, totalBytes: 100 });
    expect(queue.snapshot().at(-1)?.done).toBe(20);
    await tick();
    channel.onmessage({ doneBytes: 25, totalBytes: 100 });
    expect(queue.snapshot().at(-1)).toMatchObject({ phase: "completed", done: 101, total: 101 });
    expect(start.mock.calls[2]?.[0].localRef).toBe("next");
    queue.clear();
    expect(queue.snapshot()).toHaveLength(2);
    expect(queue.completedRevision()).toBe(1);
  });

  it("注册前点击取消，等宿主确认后只发送一次，不把取消请求当作完成", async () => {
    const queue = new EntryTransfers();
    queue.enqueue("s1", "A", file);
    const job = queue.snapshot()[0]!;
    queue.control(job, "cancel");
    queue.control(job, "cancel");
    expect(control).not.toHaveBeenCalled();
    start.mock.calls[0]![1].onmessage({ doneBytes: 0, totalBytes: null });
    await tick();
    expect(control.mock.calls.map(([request]) => request.action)).toEqual(["ack", "cancel"]);
    expect(queue.activeCount()).toBe(1);
    expect(queue.snapshot()[0]?.phase).toBe("stopping");
  });

  it("关闭连接后不会把排队或已暂停的任务发到新会话", async () => {
    const queue = new EntryTransfers();
    start.mockResolvedValueOnce(done);
    for (let i = 0; i < 3; i++) queue.enqueue("s1", "A", file);
    queue.control(queue.snapshot()[0]!, "pause");
    queue.disconnect("s1");
    queue.enqueue("s2", "A", file);
    await tick();
    expect(start.mock.calls.map(([request]) => request.sessionId)).toEqual(["s1", "s2"]);
    expect(queue.snapshot().filter(job => job.phase === "failed")).toHaveLength(2);
  });

  it("传输失败不重放，当前连接下一项继续", async () => {
    const queue = new EntryTransfers();
    start.mockRejectedValueOnce(new Error("连接中断"));
    queue.enqueue("s1", "A", file);
    queue.enqueue("s1", "A", { ...file, localRef: "second" });
    await tick();
    expect(queue.snapshot()[1]).toMatchObject({ phase: "failed", detail: "连接中断" });
    expect(start.mock.calls.map(([request]) => request.localRef)).toEqual(["local", "second"]);
    expect(queue.completedRevision()).toBe(0);
  });

  it("首项结束后，全部继续仍按提交顺序启动", async () => {
    const queue = new EntryTransfers();
    start.mockResolvedValueOnce(done);
    for (const localRef of ["first", "second", "third"]) queue.enqueue("s", "A", { ...file, localRef });
    queue.controlAll("pause");
    await tick();
    queue.controlAll("resume");
    expect(start.mock.calls.map(([request]) => request.localRef)).toEqual(["first", "second"]);
  });

  it("注册回执不会提前显示正在传输，超过 64 条短路径仍可排队", () => {
    const queue = new EntryTransfers();
    for (let i = 0; i < 65; i++) queue.enqueue("s", "A", file);
    const channel = start.mock.calls[0]![1];
    channel.onmessage({ doneBytes: 0, totalBytes: null });
    expect(queue.snapshot().at(-1)?.phase).toBe("preparing");
    channel.onmessage({ doneBytes: 0, totalBytes: 100 });
    expect(queue.snapshot().at(-1)?.phase).toBe("running");
    expect(queue.activeCount()).toBe(65);
    expect(start).toHaveBeenCalledOnce();
  });

  it("长路径占满元数据预算时明确提示，批量取消不启动排队项并释放额度", () => {
    const queue = new EntryTransfers();
    const path = "/" + "a".repeat(4095);
    for (let i = 0; i < 340; i++) queue.enqueue("s", "A", { ...file, remotePath: path });
    expect(toast.warning).toHaveBeenCalled();
    queue.controlAll("cancel");
    expect(queue.activeCount()).toBe(1);
    expect(start).toHaveBeenCalledOnce();
    queue.enqueue("s", "A", file);
    expect(queue.activeCount()).toBe(2);
    queue.controlAll("cancel");
    for (let i = 0; i < 30; i++) queue.enqueue("s", "A", { ...file, remotePath: path });
    queue.controlAll("cancel");
    expect(queue.historyTrimmed).toBe(true);
    queue.clear();
    expect(queue.historyTrimmed).toBe(false);
    expect(queue.snapshot()).toHaveLength(1);
  });
});
