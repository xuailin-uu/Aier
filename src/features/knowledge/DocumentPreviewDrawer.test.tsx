import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import type { KnowledgeDocument, KnowledgeDocumentPreview } from "../../lib/ipc/bindings";
import { DocumentPreviewDrawer } from "./DocumentPreviewDrawer";

function renderDrawer(data: KnowledgeDocumentPreview, status: KnowledgeDocument["status"]) {
  const client = new QueryClient();
  const name = "手册." + data.format;
  const document: KnowledgeDocument = {
    id: "doc", knowledgeBaseId: "base", name, relativePath: name, fileType: data.format,
    tags: [], size: 123, status, stage: status, engine: "markitdown", errorCode: null,
    errorMessage: null, chunkCount: 0, updatedAt: "2026-12-26T11:00:00Z",
  };
  function Preview() {
    const query = useQuery({ queryKey: ["preview"], queryFn: () => data, initialData: data });
    return <DocumentPreviewDrawer document={document} query={query} status={status} pending={false}
      onClose={vi.fn()} onRetry={vi.fn()} onCancel={vi.fn()} />;
  }
  const markup = renderToStaticMarkup(<QueryClientProvider client={client}><Preview /></QueryClientProvider>);
  client.clear();
  return markup;
}

it("仅上传的 PDF 可预览原件并单独开始处理", () => {
  const html = renderDrawer({ format: "pdf", content: "data:application/pdf;base64,JVBERi0=", truncated: false }, "uploaded");
  expect(html).toContain('src="data:application/pdf;base64,JVBERi0="');
  expect(html).toContain('title="手册.pdf PDF 预览"');
  expect(html).toContain("开始处理");
  expect(html).not.toContain("取消处理");
});

it("普通文档保留转义正文、截断提示和取消处理操作", () => {
  const html = renderDrawer({ format: "text", content: "<h1>内容</h1>", truncated: true }, "processing");
  expect(html).toContain("&lt;h1&gt;内容&lt;/h1&gt;");
  expect(html).toContain("仅展示前 256 KiB 内容");
  expect(html).toContain("取消处理");
  expect(html).not.toContain("<iframe");
});
