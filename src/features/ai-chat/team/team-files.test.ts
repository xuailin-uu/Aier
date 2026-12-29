import { afterEach, describe, expect, it, vi } from "vitest";
import { commands, type TeamFile, type TeamRoom } from "../../../lib/ipc/bindings";
import {
  checkTeamFile, copyTeamFile, downloadTeamFile, projectFilePage, startTeamFileDrag, teamFileBlob, teamFileId, teamFileText, uploadTeamFile,
} from "./team-files";

vi.mock("../../../lib/ipc/bindings", () => ({ commands: { aiTeamFile: vi.fn() } }));
vi.mock("../prepare-chat-files", () => ({ fileBase64: async (file: File) => {
  const bytes = new Uint8Array(await file.arrayBuffer());
  return btoa(Array.from(bytes, char => String.fromCharCode(char)).join(""));
} }));

const ipc = vi.mocked(commands.aiTeamFile);
const room: TeamRoom = {
  id: "a", generation: 1, name: "甲", projectId: null, leaderId: "x", memberIds: ["x"], avatar: "", about: "",
  roles: {}, version: 1, showNames: true, notice: "",
};
const file: TeamFile = {
  id: "decadb77-bfd1-490a-bda4-fc941b565f67", generation: 1, projectId: null, roomId: "a",
  name: "x.txt", size: 4, relativePath: "folder/x.txt", source: "upload", createdAt: "", version: 2,
  mimeType: "text/plain", modelInput: "text", preview: "text", sha256: "", reason: null,
  artifact: null, sourceRevision: null,
};

afterEach(() => { vi.unstubAllGlobals(); vi.clearAllMocks(); ipc.mockReset(); });

describe("群文件正文", () => {
  it("从当前版本复制完整 Markdown，保留中文、换行、空白与文末", async () => {
    const doc = { ...file, name: "首版 PRD.md", source: "artifact", mimeType: "text/markdown" } satisfies TeamFile;
    const text = "# 首版 PRD 📋  \r\n" + "  - 预约  \r\n".repeat(30000) + "文末\n";
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "preview", text, reason: null } });
    await expect(teamFileText(room, doc)).resolves.toBe(text);
    expect(ipc).toHaveBeenCalledWith({ roomId: room.id, generation: 1, action: { kind: "preview", fileId: file.id } });
  });

  it("原生另存只传版本标识，取消后可重试，异常回执不能当作已保存", async () => {
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "saved", saved: false } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "saved", saved: true } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "done" } });
    await downloadTeamFile(room, file);
    await downloadTeamFile(room, file);
    await expect(downloadTeamFile(room, file)).rejects.toThrow("未收到另存结果");
    expect(ipc).toHaveBeenCalledTimes(3);
    for (const [request] of ipc.mock.calls) {
      expect(request).toEqual({ roomId: room.id, generation: room.generation, action: { kind: "download", fileId: file.id } });
    }
  });

  it("拒绝跨代次、非文本、不可用或已取消的读取，不复制空结果或错误提示", async () => {
    await expect(teamFileText({ ...room, generation: 2 }, file)).rejects.toThrow("不属于");
    await expect(teamFileText(room, { ...file, preview: "binary" })).rejects.toThrow("正文");
    expect(ipc).not.toHaveBeenCalled();
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "preview", text: null, reason: "请下载原件" } });
    await expect(teamFileText(room, file)).rejects.toThrow("请下载原件");
    const controller = new AbortController();
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "preview", text: "原文", reason: null } });
    const pending = teamFileText(room, file, controller.signal);
    controller.abort();
    await expect(pending).rejects.toMatchObject({ name: "AbortError" });
  });
});

describe("群文件版本传输", () => {
  it("目录相对路径与分片进度按宿主回执提交，完整导入后才报告 100%", async () => {
    const size = 256 * 1024 + 3;
    const bytes = new Uint8Array(size);
    bytes.set([255, 233, 0], size - 3);
    const disk = new File([bytes], file.name);
    Object.defineProperty(disk, "webkitRelativePath", { value: file.relativePath });
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "upload", offset: 0, uploadId: "u" } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "upload", offset: size - 3, uploadId: "u" } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "upload", offset: size, uploadId: "u" } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "file", file: { ...file, size } } });
    const progress = vi.fn();
    expect(await uploadTeamFile(room, disk, new AbortController().signal, progress)).toMatchObject({ size, id: file.id });
    expect(ipc.mock.calls.map(([req]) => req.action)).toEqual([
      { kind: "begin", relativePath: file.relativePath, size },
      { kind: "append", uploadId: "u", dataBase64: expect.any(String), offset: 0 },
      { kind: "append", uploadId: "u", dataBase64: "/+kA", offset: size - 3 },
      { kind: "finish", uploadId: "u" },
    ]);
    expect(progress.mock.calls).toEqual([[(size - 3) / size], [1]]);
  });

  it("中途终止只有一次取消，没有发布", async () => {
    const abort = new AbortController();
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "upload", offset: 0, uploadId: "u" } })
      .mockImplementationOnce(async () => {
        abort.abort();
        return { status: "ok", data: { kind: "upload", offset: file.size, uploadId: "u" } };
      })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "done" } });
    await expect(uploadTeamFile(room, new File(["test"], file.name), abort.signal, vi.fn())).rejects.toMatchObject({ name: "AbortError" });
    expect(ipc.mock.calls.map(([req]) => req.action.kind)).toEqual(["begin", "append", "cancel"]);
  });

  it("发送前或任一回执到达前取消，不会发布完成进度或继续排队", async () => {
    const disk = new File(["test"], file.name);
    const controller = new AbortController();
    controller.abort();
    await expect(uploadTeamFile(room, disk, controller.signal, vi.fn())).rejects.toMatchObject({ name: "AbortError" });
    expect(ipc).not.toHaveBeenCalled();
    for (const stage of ["begin", "finish"]) {
      const pending = new AbortController();
      const progress = vi.fn();
      ipc.mockImplementation(async ({ action }) => {
        if (stage === action.kind) pending.abort();
        if (action.kind === "cancel") return { status: "ok", data: { kind: "done" } };
        if (action.kind === "finish") return { status: "ok", data: { kind: "file", file } };
        return { status: "ok", data: { kind: "upload", offset: action.kind === "begin" ? 0 : file.size, uploadId: "u" } };
      });
      await expect(uploadTeamFile(room, disk, pending.signal, progress)).rejects.toMatchObject({ name: "AbortError" });
      expect(progress).not.toHaveBeenCalled();
      expect(ipc.mock.calls.map(([req]) => req.action.kind)).toEqual(stage === "begin" ?
        ["begin", "cancel"] : ["begin", "append", "finish", "cancel"]);
      ipc.mockClear();
    }
  });

  it("错误的起始偏移不能跳过首段，空文件仍然可以发布", async () => {
    const disk = new File([], file.name);
    const progress = vi.fn();
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "upload", offset: 1, uploadId: "bad" } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "done" } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "upload", offset: 0, uploadId: "u" } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "file", file: { ...file, size: 0 } } });
    await expect(uploadTeamFile(room, disk, new AbortController().signal, progress)).rejects.toThrow("起始位置");
    await expect(uploadTeamFile(room, disk, new AbortController().signal, progress)).resolves.toMatchObject({ size: 0 });
    expect(progress.mock.calls).toEqual([[1]]);
    expect(ipc.mock.calls.map(([req]) => req.action.kind)).toEqual(["begin", "cancel", "begin", "finish"]);
  });

  it("读到半途取消不会把已收字节返回给预览，也不请求下一页", async () => {
    const abort = new AbortController();
    ipc.mockImplementationOnce(async () => {
      abort.abort();
      return { status: "ok", data: { kind: "bytes", dataBase64: "YWI=", nextOffset: 2, done: false } };
    });
    await expect(teamFileBlob(room, file, abort.signal)).rejects.toMatchObject({ name: "AbortError" });
    expect(ipc).toHaveBeenCalledOnce();
  });

  it("分片返回错误或回执偏移不一致时清理暂存", async () => {
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "upload", offset: 0, uploadId: "u" } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "upload", offset: 9, uploadId: "u" } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "done" } });
    await expect(uploadTeamFile(room, new File(["test"], file.name), new AbortController().signal, vi.fn()))
      .rejects.toThrow("进度不一致");
    expect(ipc.mock.calls.at(-1)?.[0].action).toEqual({ kind: "cancel", uploadId: "u" });
  });

  it("逐页取回完整字节并拒绝缺页或无效范围", async () => {
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "bytes", dataBase64: "dGU=", nextOffset: 2, done: false } })
      .mockResolvedValueOnce({ status: "ok", data: { kind: "bytes", dataBase64: "c3Q=", nextOffset: 4, done: true } });
    expect(await (await teamFileBlob(room, file)).text()).toBe("test");
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "bytes", dataBase64: "", nextOffset: 0, done: false } });
    await expect(teamFileBlob(room, file)).rejects.toThrow("分片不完整");
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "bytes", dataBase64: "dGU=", nextOffset: 4, done: true } });
    await expect(teamFileBlob(room, file)).rejects.toThrow("分片不完整");
  });

  it("文件复制只写入可在本群回读的版本句柄，拖拽和粘贴都能解析", async () => {
    const saved = new Map<string, string>();
    const transfer: Pick<DataTransfer, "getData" | "setData" | "effectAllowed"> = {
      effectAllowed: "none",
      setData: (type, data) => { saved.set(type, data); },
      getData: (type: string) => saved.get(type) ?? "",
    };
    startTeamFileDrag(transfer, file);
    expect(transfer.effectAllowed).toBe("copy");
    expect(teamFileId(transfer)).toEqual(file.id);
    saved.clear();
    vi.stubGlobal("navigator", { clipboard: { writeText: (text: string) => saved.set("text/plain", text) } });
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "bytes", dataBase64: "", nextOffset: 4, done: true } });
    await copyTeamFile(room, file);
    expect(ipc.mock.calls[0]?.[0]).toEqual({
      roomId: room.id, generation: 1, action: { kind: "read", fileId: file.id, offset: file.size },
    });
    expect(teamFileId(transfer)).toEqual(file.id);
    saved.set("text/plain", "Aier://team-files/../../x");
    expect(teamFileId(transfer)).toBeNull();
    saved.set("text/plain", file.id);
    expect(teamFileId(transfer)).toBeNull();
  });

  it("拒绝跨群、旧代次和已改绑的下载、复制和读取请求", async () => {
    for (const changed of [{ ...room, id: "b" }, { ...room, generation: 2 }, { ...room, projectId: "c" }]) {
      await expect(downloadTeamFile(changed, file)).rejects.toThrow("不属于");
      await expect(copyTeamFile(changed, file)).rejects.toThrow("不属于");
      await expect(teamFileBlob(changed, file)).rejects.toThrow("不属于");
    }
    expect(ipc).not.toHaveBeenCalled();
    ipc.mockRejectedValueOnce(new Error("已撤销"));
    await expect(checkTeamFile(room, file)).rejects.toThrow("已撤销");
  });
});

describe("绑定项目按页选择", () => {
  const current = { ...room, projectId: "bound" };
  const root = { path: [], after: null, next: null };
  it("只发送群组和代次，目录内多页搜索可以继续且不漏后续文件", async () => {
    const signal = new AbortController().signal;
    ipc.mockResolvedValueOnce({ status: "ok", data: {
      kind: "entries", entries: [{ name: "部门", kind: "directory" }, { name: "不可读", kind: "unavailable" }], nextAfter: "page2",
    } }).mockResolvedValueOnce({ status: "ok", data: {
      kind: "entries", entries: [{ name: "同名.md", kind: "file" }], nextAfter: null,
    } }).mockResolvedValueOnce({ status: "ok", data: {
      kind: "entries", entries: [{ name: "同名.md", kind: "file" }], nextAfter: null,
    } });
    const first = await projectFilePage(current, root, "同名", signal);
    expect(first.items).toEqual([{ path: ["部门", "同名.md"], kind: "file" }]);
    expect(first.skipped).toBe(1);
    if (!first.next) throw new Error("遗漏后续页");
    const last = await projectFilePage(current, first.next, "同名", signal);
    expect(last.items).toEqual([{ path: ["同名.md"], kind: "file" }]);
    expect(last.next).toBeNull();
    expect(ipc.mock.calls.map(([request]) => request)).toEqual([
      { roomId: room.id, generation: 1, action: { kind: "listProject", relativePath: [], after: null } },
      { roomId: room.id, generation: 1, action: { kind: "listProject", relativePath: ["部门"], after: null } },
      { roomId: room.id, generation: 1, action: { kind: "listProject", relativePath: [], after: "page2" } },
    ]);
  });

  it("撤销授权、重复游标或取消后不能继续翻页", async () => {
    const controller = new AbortController();
    const cursor = { ...root, after: "page2" };
    ipc.mockRejectedValueOnce(new Error("权限已撤销"))
      .mockResolvedValueOnce({ status: "ok", data: { kind: "entries", entries: [], nextAfter: "page2" } });
    await expect(projectFilePage(current, cursor, "", controller.signal)).rejects.toThrow("权限已撤销");
    await expect(projectFilePage(current, cursor, "", controller.signal)).rejects.toThrow("分页异常");
    controller.abort();
    await expect(projectFilePage(current, root, "", controller.signal)).rejects.toMatchObject({ name: "AbortError" });
    expect(ipc).toHaveBeenCalledTimes(2);
  });
});

describe("文件来源定位与图片复制", () => {
  it("定位到源文件所在分页后仍然可以向前翻页", async () => {
    ipc.mockResolvedValueOnce({ status: "ok", data: {
      kind: "entries", entries: [{ name: "其他.md", kind: "file" }], nextAfter: "p2",
    } }).mockResolvedValueOnce({ status: "ok", data: {
      kind: "entries", entries: [{ name: "定位.md", kind: "file" }], nextAfter: null,
    } });
    const project = { ...room, projectId: "p" };
    const result = await projectFilePage(project, { path: ["目录"], after: null, next: null },
      "", new AbortController().signal, "定位.md");
    expect(result.items[0]?.path).toEqual(["目录", "定位.md"]);
    expect(result.traversed.map(cursor => cursor.after)).toEqual(["p2"]);
    expect(result.next).toBeNull();
  });

  it("已授权的 PNG 按图像原件写入剪贴板，跨项目请求在读文件前被拒绝", async () => {
    const png = { ...file, preview: "image", mimeType: "image/png" } satisfies TeamFile;
    const written: Blob[] = [];
    class ImageItem {
      constructor(readonly data: Record<string, Promise<Blob>>) {}
    }
    vi.stubGlobal("ClipboardItem", ImageItem);
    vi.stubGlobal("navigator", { clipboard: { write: async ([item]: ImageItem[]) => {
      const image = await item?.data["image/png"];
      if (image) written.push(image);
    } } });
    ipc.mockResolvedValueOnce({ status: "ok", data: { kind: "bytes", dataBase64: "iVBORw==", nextOffset: 4, done: true } });
    await copyTeamFile(room, png);
    expect(written[0]?.type).toEqual("image/png");
    expect(new Uint8Array(await written[0]!.arrayBuffer())).toEqual(new Uint8Array([137, 80, 78, 71]));
    await expect(copyTeamFile({ ...room, projectId: "other" }, png)).rejects.toThrow("不属于");
    expect(written).toHaveLength(1);
    expect(ipc).toHaveBeenCalledOnce();
  });
});
