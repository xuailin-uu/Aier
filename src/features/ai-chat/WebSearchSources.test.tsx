import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { WebSourceList } from "./WebSearchSources";

const url = "https://www.example.org/docs/start?lang=zh#setup";

function sidebar(title: string, snippet: string, href = url) {
  const client = new QueryClient();
  const html = renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <WebSourceList layout="sidebar" sources={[{ url: href, title, snippet }]} />
    </QueryClientProvider>,
  );
  client.clear();
  expect(html).toContain(`href="${href}"`);
  expect(html).toContain("data-reply-preview-boundary");
  expect(html.match(/<a /gu)).toHaveLength(1);
  return html.replace(/<[^>]*>/gu, "");
}

it.each(["", " example.org ", "www.example.org", url, "www.example.org/docs/start?lang=zh#setup", "example.org/docs/start?lang=zh#setup"])(
  "侧栏标题为 %s 时只显示一次该页地址，保留路径、查询和片段",
  title => expect(sidebar(title, url)).toBe(url),
);

it("来源首页的等价网址和域名不重复显示", () => {
  expect(sidebar("https://EXAMPLE.org/", "example.org", "https://example.org")).toBe("https://example.org");
});

it("保留有效标题和摘要，省略重复的来源信息", () => {
  expect(sidebar("入门指南", "安装和配置")).toBe("example.org入门指南安装和配置");
  expect(sidebar("入门指南", url)).toBe("example.org入门指南");
  expect(sidebar("入门指南", " 入门指南 ")).toBe("example.org入门指南");
  expect(sidebar("", "安装和配置")).toBe(url + "安装和配置");
});

it("同站不同页面或参数的摘要不会被误删", () => {
  const other = "https://www.example.org/docs/start?lang=en#setup";
  expect(sidebar("入门指南", other)).toBe("example.org入门指南" + other);
  expect(sidebar("入门指南", "example.org/docs/other")).toBe("example.org入门指南example.org/docs/other");
});

it("缺少标题时不将带凭据的网址作为可见文字", () => {
  const privateUrl = "https://name:secret@example.org/docs";
  expect(sidebar("", privateUrl, privateUrl)).toBe("example.org");
});
