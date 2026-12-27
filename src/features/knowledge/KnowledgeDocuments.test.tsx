import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { expect, it } from "vitest";
import { WorkspaceProtectionProvider } from "../../components/shell/WorkspaceProtection";
import { WorkspacePaneContext } from "../../lib/workspace-resources";
import { KnowledgeDocuments } from "./KnowledgeDocuments";
import { documentListOptions } from "./document-queries";

it("shows documents in a visible split even when another route owns the URL, and detaches a retained list", () => {
  const client = new QueryClient();
  client.setQueryData(documentListOptions("base", true).queryKey, [{
    id: "doc", knowledgeBaseId: "base", name: "visible.md", relativePath: "visible.md",
    fileType: "md", tags: [], size: 20, status: "processing", stage: "embedding",
    engine: "markitdown", errorCode: null, errorMessage: null, chunkCount: 0,
    updatedAt: "2026-12-26T11:00:00Z",
  }]);
  function render(pane: "split" | "retained") {
    return renderToStaticMarkup(
      <MemoryRouter initialEntries={[pane === "split" ? "/overview" : "/ai/knowledge"]}>
        <QueryClientProvider client={client}>
          <WorkspacePaneContext.Provider value={{ path: "/ai/knowledge", pane }}>
            <WorkspaceProtectionProvider><KnowledgeDocuments id="base" onPendingChange={() => {}} /></WorkspaceProtectionProvider>
          </WorkspacePaneContext.Provider>
        </QueryClientProvider>
      </MemoryRouter>,
    );
  }
  expect(render("split")).toContain("visible.md");
  expect(render("retained")).not.toContain("knowledge-document-content");
  expect(render("split")).toContain("visible.md");
  client.clear();
});
