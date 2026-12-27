import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { expect, it, vi } from "vitest";
import { WorkspacePaneContext } from "../../lib/workspace-resources";
import { OverviewPage } from "./OverviewPage";
import { readTodayScheduleSnapshot } from "../schedule/today";

vi.mock("../schedule/today", () => ({
  readTodayScheduleSnapshot: vi.fn(() => ({ date: "2026-12-26", entries: [], writable: true, completed: 0, total: 0 })),
}));
vi.mock("../ai-settings/identity", () => ({ AiEntityIcon: () => null }));

it("keeps a hidden layout editor free of charts, log queries and schedule reads", () => {
  const client = new QueryClient();
  function render(pane: "retained" | "split") {
    return renderToStaticMarkup(
      <MemoryRouter initialEntries={["/system/ports"]}>
        <QueryClientProvider client={client}>
          <WorkspacePaneContext.Provider value={{ path: "/overview", pane }}>
            <OverviewPage />
          </WorkspacePaneContext.Provider>
        </QueryClientProvider>
      </MemoryRouter>,
    );
  }
  expect(render("retained")).toBe("");
  expect(client.getQueryCache().getAll()).toHaveLength(0);
  expect(readTodayScheduleSnapshot).not.toHaveBeenCalled();
  expect(render("split")).toContain("自定义布局");
  expect(readTodayScheduleSnapshot).toHaveBeenCalledTimes(1);
  client.clear();
});
