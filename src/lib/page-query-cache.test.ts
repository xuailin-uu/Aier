import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { expect, it } from "vitest";
import { trimPageResults } from "./page-query-cache";

it("只回收同类旧列表，保留分屏使用中、挂载中和读取中的查询", async () => {
  const client = new QueryClient();
  for (let page = 1; page <= 4; page++) client.setQueryData(["list", page], page, { updatedAt: page });
  client.setQueryData(["detail"], "detail");
  const active = new QueryObserver(client, { queryKey: ["list", 1], enabled: false });
  const detach = active.subscribe(() => {});
  const pending = new QueryObserver(client, { queryKey: ["list", 5], enabled: false });
  const reading = client.fetchQuery({ queryKey: ["list", 6], queryFn: async () => 6 });
  try {
    trimPageResults(client, ["list"]);
    expect(client.getQueryData(["list", 2])).toBeUndefined();
    expect(client.getQueryData(["detail"])).toBe("detail");
    expect(pending.getCurrentQuery()).toBe(client.getQueryCache().find({ queryKey: ["list", 5] }));
    await reading;
    expect([1, 3, 4, 6].map(page => client.getQueryData(["list", page]))).toEqual([1, 3, 4, 6]);
  } finally {
    detach();
    client.clear();
  }
});
