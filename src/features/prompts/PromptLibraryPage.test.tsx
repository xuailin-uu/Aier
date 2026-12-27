import { QueryClient, QueryClientProvider, QueryObserver } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import { type PromptLibrary } from "../../lib/ipc/bindings";
import { WorkspacePaneContext } from "../../lib/workspace-resources";
import { PromptLibraryPage } from "./PromptLibraryPage";
import { promptLibraryQueryKey, promptLibraryQueryOptions } from "./prompt-preload";

const data: PromptLibrary = {
  categories: [], tags: [],
  prompts: [{
    id: "fixture", title: "部署记录", content: "本地草稿", category: null, tags: [],
    createdAt: "2026-11-10T11:00:00Z", updatedAt: "2026-12-26T11:30:00Z",
  }],
};

afterEach(() => vi.useRealTimers());

it("detaches prompt list cards while their operation owner is retained", () => {
  const client = new QueryClient();
  client.setQueryData(promptLibraryQueryKey, data);
  function render(pane: "split" | "retained") {
    return renderToStaticMarkup(
      <QueryClientProvider client={client}>
        <WorkspacePaneContext.Provider value={{ path: "/ai/prompt", pane }}>
          <PromptLibraryPage />
        </WorkspacePaneContext.Provider>
      </QueryClientProvider>,
    );
  }
  expect(render("split")).toContain("部署记录");
  expect(render("retained")).not.toContain("prompt-library-results");
  client.clear();
});

it("shares preloaded prompts with the picker and reclaims them after the final observer and freshness interval", async () => {
  vi.useFakeTimers();
  const client = new QueryClient();
  const read = vi.fn(async () => data);
  const options = { ...promptLibraryQueryOptions(), queryFn: read };
  await client.prefetchQuery(options);
  const releaseList = new QueryObserver(client, options).subscribe(() => {});
  const releasePicker = new QueryObserver(client, options).subscribe(() => {});
  releaseList();
  await vi.advanceTimersByTimeAsync(options.staleTime);
  expect(read).toHaveBeenCalledTimes(1);
  expect(client.getQueryData(promptLibraryQueryKey)).toEqual(data);
  releasePicker();
  await vi.advanceTimersByTimeAsync(options.staleTime);
  expect(client.getQueryState(promptLibraryQueryKey)).toBeUndefined();
  expect(vi.getTimerCount()).toBe(0);
  client.clear();
});
