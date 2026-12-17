import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import { commands } from "../../lib/ipc/bindings";
import { readLinkPreview, ReplyLink, ReplySources } from "./reply-link";

function renderLink(href: string, assistant = true) {
  return renderToStaticMarkup(
    <ReplySources.Provider value={assistant ? [] : null}>
      <ReplyLink href={href}><a href={href}>原始链接</a></ReplyLink>
    </ReplySources.Provider>,
  );
}

it("仅为回复中的网页链接增加预览，保留单个原始锚点", () => {
  const url = "https://example.org/docs?q=1#intro";
  const html = renderLink(url);
  expect(html).toContain('data-state="closed"');
  expect(html.match(/<a /g)).toHaveLength(1);
  expect(html).toContain(url);
  expect(renderLink(url, false)).not.toContain("data-state");
});

it.each(["#intro", "file:///D:/a.md", "https://name:secret@example.org/"])(
  "跳过本地、片段与含凭据的链接 %#", href => {
    expect(renderLink(href)).not.toContain("data-state");
  },
);

afterEach(() => { vi.restoreAllMocks(); });

const metadata = { title: "标题", description: "摘要", imageDataUrl: null, iconDataUrl: null };

it("关闭预览时按请求 ID 取消，忽略已经在途的旧回执", async () => {
  const read = vi.spyOn(commands, "previewAiMessageLink").mockResolvedValue({ status: "ok", data: metadata });
  const cancel = vi.spyOn(commands, "cancelAiMessageLinkPreview").mockResolvedValue({ status: "ok", data: null });
  const controller = new AbortController();
  const pending = readLinkPreview("https://example.org/", controller.signal);
  controller.abort();
  await expect(pending).rejects.toMatchObject({ name: "AbortError" });
  expect(cancel).toHaveBeenCalledWith(read.mock.calls[0]?.[1]);
  await expect(readLinkPreview("https://example.org/", controller.signal)).rejects.toMatchObject({ name: "AbortError" });
  expect(read).toHaveBeenCalledTimes(1);
});

it("收到图文回执后解除取消监听", async () => {
  vi.spyOn(commands, "previewAiMessageLink").mockResolvedValue({ status: "ok", data: metadata });
  const cancel = vi.spyOn(commands, "cancelAiMessageLinkPreview").mockResolvedValue({ status: "ok", data: null });
  const controller = new AbortController();
  await expect(readLinkPreview("https://example.org/", controller.signal)).resolves.toEqual(metadata);
  controller.abort();
  expect(cancel).not.toHaveBeenCalled();
});
