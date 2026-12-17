import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { AiReplyPreview, FilePreview } from "../../lib/ipc/bindings";
import { MemoryRouter } from "react-router-dom";
import { WorkspaceProtectionProvider } from "../../components/shell/WorkspaceProtection";
import { useFileDraft } from "./use-file-draft";
import { ProjectFilePreview } from "./ProjectFilePreview";
import ReplyFilePreview from "./ReplyFilePreview";

function renderPreview(title: string, kind: FilePreview["kind"], truncated = false) {
  const client = new QueryClient();
  const path = "reports/" + title;
  client.setQueryData<AiReplyPreview>(["ai", "reply-preview", "chat", path], {
    revision: truncated ? null : "revision", preview: { kind, mimeType: "text/plain", dataUrl: null, text: "<h1>报告</h1>", truncated },
  });
  function Preview() {
    const slot = useFileDraft();
    return <ReplyFilePreview slot={slot} tab={{ kind: "replyFile", id: "file", conversationId: "chat", path, title }} />;
  }
  return renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <MemoryRouter><WorkspaceProtectionProvider><Preview /></WorkspaceProtectionProvider></MemoryRouter>
    </QueryClientProvider>,
  );
}

it.each(["index.html", "报告.HTM", "report.HTML"])("宿主返回文本的 %s 在沙箱中渲染", title => {
  const html = renderPreview(title, "text");
  expect(html).toContain("<iframe");
  expect(html).toContain('sandbox=""');
  expect(html).toContain("Content-Security-Policy");
  expect(html).toContain("&lt;h1&gt;报告&lt;/h1&gt;");
  expect(html).not.toContain("text-code-editor");
});

it("网页类型直接渲染，文件名中间包含 .html 的普通文本仍使用只读编辑器", () => {
  expect(renderPreview("report", "webpage")).toContain("<iframe");
  const text = renderPreview("report.html.txt", "text");
  expect(text).toContain("text-code-editor--document");
  expect(text).not.toContain("<iframe");
});

it.each(["README.md", "index.html", "notes.MARKDOWN"])("%s 默认预览并可切换到源代码编辑", title => {
  const html = renderPreview(title, "text");
  expect(html).toContain('aria-label="编辑源代码"');
  expect(html).toContain('aria-label="保存"');
  expect(html).not.toContain("text-code-editor");
  expect(html).toContain(title.endsWith("html") ? "<iframe" : "ai-project-panel__markdown");
});

it("截断的 Markdown 只可查看源代码", () => {
  const html = renderPreview("README.md", "text", true);
  expect(html).toContain('aria-label="查看源代码"');
  expect(html).not.toContain('aria-label="保存"');
});

it.each(["main.ts", "README.md", "detail.html", ".toolbox-project", "报告.PDF"])("项目目录打开 %s", title => {
  const client = new QueryClient();
  client.setQueryData(["ai", "project-file", "project", "root", title], {
    ...(title.endsWith(".PDF") ? { kind: "pdf", content: "data:application/pdf;base64,JVBERi0=" }
      : { kind: title.endsWith(".md") ? "markdown" : "text", content: "hello", revision: "v1" }),
  });
  function Preview() {
    const slot = useFileDraft();
    return <ProjectFilePreview slot={slot} projectId="project" directory="root" onClose={() => undefined}
      file={{ key: title, parts: [title], title }} />;
  }
  const html = renderToStaticMarkup(<QueryClientProvider client={client}>
    <MemoryRouter><WorkspaceProtectionProvider><Preview /></WorkspaceProtectionProvider></MemoryRouter>
  </QueryClientProvider>);
  if (title.endsWith(".PDF")) {
    expect(html).toContain('src="data:application/pdf;base64,JVBERi0="');
    expect(html).toContain('title="报告.PDF PDF 预览"');
    expect(html).not.toMatch(/text-code-editor|aria-label="保存"/);
    return;
  }
  expect(html.includes('aria-label="保存"')).toBe(title !== ".toolbox-project");
  expect(html.includes("text-code-editor--document")).toBe(!/\.(md|html)$/.test(title));
});
