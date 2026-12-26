import { expect, it, vi } from "vitest";
import { runModelPoolTest, selectedTestModels } from "./model-pool-test";

const models = [
  { id: "first", category: "text" },
  { id: "second", category: "embedding" },
  { id: "third", category: "reranker" },
  { id: "fourth", category: "multimodal" },
  { id: "image", category: "image" },
] as const;

it("完整测试模型池，限制并发，跳过图像，单项失败后继续", async () => {
  let active = 0;
  let peak = 0;
  const results = new Map<string, string | null>();
  const probe = vi.fn(async (id: string) => {
    peak = Math.max(peak, ++active);
    await Promise.resolve();
    active--;
    if (id === "second") throw new Error("请求超时");
  });
  const summary = await runModelPoolTest(models, probe, new AbortController().signal,
    (id, failure) => results.set(id, failure));
  expect(peak).toBe(2);
  expect(probe.mock.calls.flat()).toEqual(["first", "second", "third", "fourth"]);
  expect(summary).toEqual({ completed: 4, failed: 1, skipped: 1 });
  expect(Object.fromEntries(results)).toEqual({ first: null, second: "请求超时", third: null, fourth: null });
});

it("页面卸载后不再派发或回写在途结果", async () => {
  const controller = new AbortController();
  const probe = vi.fn(async () => {});
  const report = vi.fn();
  const task = runModelPoolTest(models, probe, controller.signal, report);
  controller.abort();
  await task;
  expect(probe).toHaveBeenCalledTimes(2);
  expect(report).not.toHaveBeenCalled();
});

it("空池与全图像池都不会发出请求", async () => {
  const probe = vi.fn(async () => {});
  for (const pool of [[], [models[4]]]) {
    expect(await runModelPoolTest(pool, probe, new AbortController().signal, vi.fn()))
      .toEqual({ completed: 0, failed: 0, skipped: pool.length });
  }
  expect(probe).not.toHaveBeenCalled();
});

it("按过滤后的完整列表测试，排除未勾选项、图像模型和过滤外模型", async () => {
  const filtered = Array.from({ length: 14 }, (_, i) => ({ id: String(i), category: "text" as const }));
  const selected = selectedTestModels([...filtered, models[4]], new Set(["1", "12"]));
  const probe = vi.fn(async (_id: string) => {});
  await runModelPoolTest(selected, probe, new AbortController().signal, vi.fn());
  expect(probe.mock.calls.flat()).toEqual(["0","2","3","4","5","6","7","8","9","10","11","13"]);
  expect(selectedTestModels(filtered, new Set(filtered.map(model => model.id)))).toEqual([]);
  expect(selectedTestModels(filtered, new Set())).toEqual(filtered);
});
