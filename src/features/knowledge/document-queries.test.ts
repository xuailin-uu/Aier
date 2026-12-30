import { environmentManager, QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { commands, type KnowledgeDocument } from "../../lib/ipc/bindings";
import { documentListOptions } from "./document-queries";

const file: KnowledgeDocument = {
  id: "doc", knowledgeBaseId: "base", name: "draft.md", relativePath: "draft.md",
  fileType: "md", tags: [], size: 20, status: "processing", stage: "embedding",
  engine: "markitdown", errorCode: null, errorMessage: null, chunkCount: 0,
  updatedAt: "2026-12-26T11:00:00Z",
};
const isServer = environmentManager.isServer();
beforeEach(() => {
  vi.useFakeTimers();
  environmentManager.setIsServer(() => false);
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
  environmentManager.setIsServer(() => isServer);
});

it("leaves uploaded documents idle until the user starts processing", async () => {
  const client = new QueryClient();
  const list = vi.spyOn(commands, "listKnowledgeDocuments").mockResolvedValue({
    status: "ok", data: [{ ...file, status: "uploaded", stage: "uploaded" }],
  });
  const observer = new QueryObserver(client, documentListOptions("base", true));
  const detach = observer.subscribe(() => {});
  await vi.advanceTimersByTimeAsync(6000);
  expect(list).toHaveBeenCalledTimes(1);
  expect(observer.getCurrentResult().data?.[0]?.status).toBe("uploaded");
  detach();
  await vi.advanceTimersByTimeAsync(1);
  expect(client.getQueryCache().getAll()).toHaveLength(0);
  client.clear();
});

it("does not requeue a hidden native job and stops polling completed documents after return", async () => {
  const client = new QueryClient();
  const list = vi.spyOn(commands, "listKnowledgeDocuments").mockResolvedValue({ status: "ok", data: [file] });
  const cancel = vi.spyOn(commands, "cancelKnowledgeDocument");
  const retry = vi.spyOn(commands, "retryKnowledgeDocument");
  const observer = new QueryObserver(client, documentListOptions("base", true));
  const detach = observer.subscribe(() => {});
  await vi.advanceTimersByTimeAsync(4000);
  expect(list).toHaveBeenCalledTimes(3);
  observer.setOptions(documentListOptions("base", false));
  list.mockResolvedValue({ status: "ok", data: [{ ...file, status: "completed" }] });
  await vi.advanceTimersByTimeAsync(120_000);
  expect(list).toHaveBeenCalledTimes(3);
  observer.setOptions(documentListOptions("base", true));
  await vi.advanceTimersByTimeAsync(4000);
  expect(observer.getCurrentResult().data?.[0]?.status).toBe("completed");
  expect(list).toHaveBeenCalledTimes(4);
  expect(cancel).not.toHaveBeenCalled();
  expect(retry).not.toHaveBeenCalled();
  detach();
  await vi.advanceTimersByTimeAsync(1);
  expect(client.getQueryCache().getAll()).toHaveLength(0);
  expect(vi.getTimerCount()).toBe(0);
  client.clear();
});
