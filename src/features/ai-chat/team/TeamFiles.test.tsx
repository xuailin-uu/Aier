import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { TeamFile, TeamRoom, TeamState } from "./team-api";
import { TeamAttachmentMenu, TeamFileCard, TeamFilePicker } from "./TeamFiles";

vi.mock("../../../components/ai-elements", () => ({ MessageResponse: () => null }));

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
const noop = () => {};

describe("群文件界面", () => {
  it("文件卡片可拖动，放入对话框是独立操作", () => {
    const html = renderToStaticMarkup(<TeamFileCard room={room} file={file} onPreview={noop} onInsert={noop} />);
    expect(html).toContain('draggable="true"');
    expect(html).toContain("用户上传 · v2 · folder/x.txt");
    expect(html).toContain("放入对话框");
    expect(html).not.toContain("复制");
    expect(html).not.toContain("引用");
    expect(html).not.toContain("下载");
  });
  it("群组产物卡片提供正文复制及原件下载，二进制产物仅可下载", () => {
    const doc = { ...file, name: "首版 PRD.md", source: "artifact", mimeType: "text/markdown" } satisfies TeamFile;
    const card = (preview: TeamFile["preview"]) =>
      renderToStaticMarkup(<TeamFileCard room={room} file={{ ...doc, preview }} onPreview={noop} />);
    expect(card("text")).toContain('role="toolbar"');
    expect(card("text")).toContain("复制正文");
    expect(card("text")).toContain("下载");
    expect(card("binary")).not.toContain("复制正文");
    expect(card("binary")).toContain("下载");
  });

  it("展示文件处理方式，不能用选取成功表示模型已读取内容", () => {
    const cases = [
      ["text", "已解析为文本"], ["image", "支持视觉输入"], ["file", "支持文件输入"],
      ["unavailable", "文件内容不会发送给模型"],
    ] as const;
    for (const [modelInput, description] of cases) {
      const html = renderToStaticMarkup(<TeamFileCard room={room} file={{ ...file, modelInput }} onPreview={noop} />);
      expect(html).toContain(description);
    }
  });
  it("文件与文件夹选择保留多选，禁用时不接受用户输入", () => {
    const html = renderToStaticMarkup(<TeamAttachmentMenu onPick={noop} onUpload={noop} disabled />);
    expect(html.match(/type="file"/gu)).toHaveLength(2);
    expect(html.match(/multiple=""/gu)).toHaveLength(2);
    expect(html).toContain('webkitdirectory=""');
    expect(html).toMatch(/<button[^>]*disabled/);
  });
  it("右栏筛选不显示已改绑、跨群和旧代次的版本", () => {
    const data: TeamState = {
      rooms: [room], turns: [], members: [], categories: [], messages: [], revision: 1, schemaVersion: 2, notes: [],
      files: [{ ...file, projectId: "another" }, { ...file, roomId: "other" }, { ...file, generation: 0 }],
    };
    const client = new QueryClient();
    const render = (source: "all" | "project") => renderToStaticMarkup(
      <QueryClientProvider client={client}>
        <TeamFilePicker room={room} data={data} initialSource={source} onClose={noop}
          onLocate={noop} onInsert={noop} onPreview={noop} />
      </QueryClientProvider>,
    );
    const html = render("all");
    for (const text of ["全部", "群组产物", "用户上传", "项目文件", "暂无文件"]) expect(html).toContain(text);
    expect(html).not.toContain("x.txt");
    expect(render("project")).toContain("群组尚未绑定项目");
    client.clear();
  });
});

it("授权项目来源显示版本，旧代次和异项目来源不泄露原文件路径", () => {
  const active = { ...room, projectId: "p" };
  const version = { ...file, projectId: "p", source: "project" } satisfies TeamFile;
  const client = new QueryClient();
  const data: TeamState = {
    rooms: [active], turns: [], members: [], categories: [], messages: [], revision: 1, schemaVersion: 2, notes: [],
    files: [version],
  };
  const render = (locate: TeamFile) => renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <TeamFilePicker room={active} data={data} locate={locate} onClose={noop}
        onLocate={noop} onInsert={noop} onPreview={noop} />
    </QueryClientProvider>,
  );
  const html = render(version);
  expect(html).toContain("项目文件 · v2");
  expect(html).toContain("folder/x.txt");
  expect(html).toContain("打开所在目录");
  for (const other of [{ ...version, projectId: "other" }, { ...version, generation: 0 }]) {
    const denied = render(other);
    expect(denied).toContain("原版本已移除");
    expect(denied).not.toContain("folder/x.txt");
  }
  client.clear();
});
