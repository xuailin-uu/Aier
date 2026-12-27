import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { expect, it } from "vitest";
import { WorkspaceProtectionProvider } from "../../components/shell/WorkspaceProtection";
import type { EnvironmentVariableSnapshot } from "../../lib/ipc/bindings";
import { WorkspacePaneContext } from "../../lib/workspace-resources";
import { EnvironmentVariablesPage } from "./EnvironmentVariablesPage";

it("detaches variable rows in a retained pane while preserving the visible source snapshot", () => {
  const client = new QueryClient();
  const snapshot: EnvironmentVariableSnapshot = {
    capturedAt: "2026-12-26T11:00:00Z", truncated: false, restoreAvailable: false, restoreLabel: null, sources: [],
    rows: [{ rowId: "var", scope: "windowsUser", sourceLabel: "用户变量", distribution: null,
      name: "TEST_PATH_FIXTURE", value: "fixture", valueKind: "string", isPath: false, redacted: false, editable: true }],
  };
  client.setQueryData(["environment-variables"], snapshot);
  function render(pane: "split" | "retained") {
    return renderToStaticMarkup(
      <MemoryRouter initialEntries={["/overview"]}>
        <QueryClientProvider client={client}>
          <WorkspaceProtectionProvider>
            <WorkspacePaneContext.Provider value={{ path: "/system/environment", pane }}>
              <EnvironmentVariablesPage />
            </WorkspacePaneContext.Provider>
          </WorkspaceProtectionProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );
  }
  expect(render("split")).toContain("TEST_PATH_FIXTURE");
  expect(render("retained")).not.toContain("TEST_PATH_FIXTURE");
  expect(client.getQueryData(["environment-variables"])).toEqual(snapshot);
  client.clear();
});
