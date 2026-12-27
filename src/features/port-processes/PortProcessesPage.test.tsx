import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { expect, it } from "vitest";
import { WorkspacePaneContext } from "../../lib/workspace-resources";
import { PortProcessesPage } from "./PortProcessesPage";

it.each([
  ["primary", "/system/ports", true, true],
  ["split", "/terminal/local", true, true],
  ["primary", "/system/network", false, false],
  ["retained", "/settings/general", true, false],
  ["retained", "/system/ports", true, false],
] as const)("renders the selected process pane only (%s, %s)", (pane, route, selected, visible) => {
  const client = new QueryClient();
  const html = renderToStaticMarkup(
    <MemoryRouter initialEntries={[route]}>
      <QueryClientProvider client={client}>
        <WorkspacePaneContext.Provider value={{ path: "/system/ports", pane }}>
          <PortProcessesPage selectedSection={selected} />
        </WorkspacePaneContext.Provider>
      </QueryClientProvider>
    </MemoryRouter>,
  );
  expect(html.includes("进程与连接")).toBe(visible);
  client.clear();
});
