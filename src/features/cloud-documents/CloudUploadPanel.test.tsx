import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { CloudUploadPanel, type UploadState } from "./CloudUploadPanel";

const state: UploadState = { progress: { total: 3, completed: 3, uploaded: 3, failed: 0, totalBytes: 15022, uploadedBytes: 15022, item: null }, items: [], running: false, error: null };
const render = (upload: UploadState) => renderToStaticMarkup(createElement(CloudUploadPanel, { upload, busy: false, onClose: () => {}, onOpen: () => {} }));
describe("upload task panel feedback", () => {
  it("reports committed task count and size with collapse and close controls", () => {
    const html = render(state);
    expect(html).toContain("全部上传成功");
    expect(html).toContain("已上传 3 个任务");
    expect(html).toContain("14.67 KB");
    expect(html).toContain('aria-label="收起上传列表"');
    expect(html).toContain('aria-label="关闭上传面板"');
  });
  it("uses completed items rather than bytes as progress for zero-byte folders", () => {
    const html = render({ ...state, running: true, progress: { ...state.progress, completed: 1, uploaded: 1, totalBytes: 0, uploadedBytes: 0 } });
    expect(html).toContain("正在上传");
    expect(html).toContain('value="1"');
    expect(html).toContain('max="3"');
    expect(html).toContain("隐藏面板，上传继续");
    expect(html).not.toContain("全部上传成功");
  });
  it("keeps partial success and a concrete failure instead of claiming success", () => {
    const html = render({ ...state, error: "文档操作超时，已完成项目保留", progress: { ...state.progress, uploaded: 1, failed: 1 } });
    expect(html).toContain("上传未全部完成");
    expect(html).toContain("1 项失败");
    expect(html).toContain('role="alert"');
    expect(html).toContain("已完成项目保留");
    expect(html).not.toContain("全部上传成功");
  });
});
