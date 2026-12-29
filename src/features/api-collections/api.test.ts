import { describe, expect, it, vi } from "vitest";
import { commands } from "../../lib/ipc/bindings";
import type { CollectionDefinition, CollectionNavigationResult, CollectionNode, CollectionNodePath } from "../../lib/ipc/bindings";
import { collectionDraftsFit, collectionSensitiveKey, getCollectionTabPaths, isCollectionDirty, listCollectionPage, refreshCollectionTabs } from "./api";

vi.mock("../../lib/ipc/bindings", () => ({ commands: { listApiCollectionNodes: vi.fn(), getApiCollectionPaths: vi.fn() } }));

const node: CollectionNode = { id: "node", collectionId: "root", parentId: "folder", kind: "http", name: "旧名称", method: "GET", position: 0, revision: 3, childCount: 0 };
const ancestor: CollectionNode = { ...node, id: "folder", parentId: "root", kind: "folder", name: "旧目录", method: null };
const definition: CollectionDefinition = { http: null, node, ancestors: [ancestor], method: "GET", url: "https://localhost/old", configuration: { environmentId: null, parameters: [], headers: [], authorization: { kind: "inherit", username: "", keyName: "", location: "header", hasSecret: false, secretDraft: null }, script: { enabled: false, code: "" } } };
const changed: CollectionNodePath = { node: { ...node, name: "新名称", revision: 4, parentId: "other" }, ancestors: [{ ...ancestor, id: "other", name: "新目录" }] };
const result: CollectionNavigationResult = { node: changed.node, previousRevision: 3, deletedCount: 0, deletedTabs: [] };

describe("collection editor metadata synchronization", () => {
  it("refreshes all open tabs across host batches in order and propagates later failures", async () => {
    const ids = Array.from({ length: 75 }, (_, i) => String(i));
    const read = vi.mocked(commands.getApiCollectionPaths).mockImplementation(async batch => ({
      status: "ok", data: batch.map(id => ({ ...changed, node: { ...node, id } })),
    }));
    expect((await getCollectionTabPaths(ids)).map(path => path.node.id)).toEqual(ids);
    expect(read.mock.calls.map(([batch]) => batch.length)).toEqual([32, 32, 11]);
    read.mockResolvedValueOnce({ status: "ok", data: [] }).mockRejectedValueOnce(new Error("second batch"));
    await expect(getCollectionTabPaths(ids)).rejects.toThrow("second batch");
  });
  it("updates title and breadcrumb after our move/rename while preserving body drafts", () => {
    const draft = { ...definition, url: "https://localhost/unsaved" };
    const [tab] = refreshCollectionTabs([{ saved: definition, draft }], [changed], result);
    expect(tab?.saved.node.revision).toBe(4);
    expect(tab?.draft.node.name).toBe("新名称");
    expect(tab?.draft.ancestors[0]?.name).toBe("新目录");
    expect(tab?.draft.url).toBe(draft.url);
    expect(tab && isCollectionDirty(tab)).toBe(true);
  });
  it("preserves a local name draft and never advances the baseline for an unrelated save", () => {
    const draft = { ...definition, node: { ...node, name: "本地草稿" } };
    const [tab] = refreshCollectionTabs([{ saved: definition, draft }], [changed]);
    expect(tab?.saved.node.revision).toBe(3);
    expect(tab?.saved.node.name).toBe("旧名称");
    expect(tab?.draft.node.name).toBe("本地草稿");
    const [own] = refreshCollectionTabs([{ saved: definition, draft }], [changed], result);
    expect(own?.draft.node.name).toBe("本地草稿");
    expect(own?.saved.node.name).toBe("新名称");
  });
  it("keeps a stale definition revision when a metadata operation used a newer revision", () => {
    const [tab] = refreshCollectionTabs([{ saved: definition, draft: definition }], [changed], { ...result, previousRevision: 4 });
    expect(tab?.saved.node.revision).toBe(3);
  });
  it("removes only confirmed deleted open tabs", () => {
    expect(refreshCollectionTabs([{ saved: definition, draft: definition }], [], { ...result, node: null, deletedTabs: [node.id], deletedCount: 10 })).toEqual([]);
    expect(refreshCollectionTabs([{ saved: definition, draft: definition }], [], { ...result, node: null, deletedTabs: [], deletedCount: 10 })).toHaveLength(1);
  });
});

it("bounds metadata concurrency and removes cancelled queued reads", async () => {
  type Response = Awaited<ReturnType<typeof commands.listApiCollectionNodes>>;
  const completions: Array<(value: Response) => void> = [];
  vi.mocked(commands.listApiCollectionNodes).mockImplementation(() => new Promise(resolve => completions.push(resolve)));
  const active = Array.from({ length: 4 }, (_, index) => listCollectionPage(`parent-${index}`, 0));
  const controller = new AbortController();
  const cancelled = listCollectionPage("cancelled", 0, controller.signal);
  const rejection = expect(cancelled).rejects.toMatchObject({ name: "AbortError" });
  const queued = listCollectionPage("last", 0);
  await vi.waitFor(() => expect(completions).toHaveLength(4));
  controller.abort(); await rejection;
  const response: Response = { status: "ok", data: { items: [], total: 0, nextOffset: null } };
  completions[0]?.(response);
  await vi.waitFor(() => expect(completions).toHaveLength(5));
  expect(vi.mocked(commands.listApiCollectionNodes).mock.calls.some(([request]) => request.parentId === "cancelled")).toBe(false);
  completions.slice(1).forEach(resolve => resolve(response));
  await Promise.all([...active, queued]);
});

it("tracks unsaved configuration and enforces the total serialized draft budget", () => {
  const draft = { ...definition, configuration: { ...definition.configuration, script: { enabled: true, code: "print('fixture')" } } };
  expect(isCollectionDirty({ saved: definition, draft })).toBe(true);
  expect(isCollectionDirty({ saved: definition, draft: structuredClone(definition) })).toBe(false);
  expect(collectionDraftsFit([{ saved: definition, draft }])).toBe(true);
  const large = { ...definition, configuration: { ...definition.configuration, script: { enabled: true, code: "x".repeat(262144) } } };
  expect(collectionDraftsFit(Array.from({ length: 32 }, () => ({ saved: large, draft: large })))).toBe(false);
  expect(collectionDraftsFit(Array.from({ length: 16 }, () => ({ saved: large, draft: large })))).toBe(true);
});

it("requires protected inputs for known credential field names", () => {
  for (const key of ["Authorization", "x-api-key", "client_secret", "access_token", "Cookie"]) expect(collectionSensitiveKey(key)).toBe(true);
  for (const key of ["lang", "region", "X-Team"]) expect(collectionSensitiveKey(key)).toBe(false);
});

it("protects body and default-header edits with the same dirty-tab and serialized budget rules", () => {
  const http: NonNullable<CollectionDefinition["http"]> = { settings: { protocol: "auto", followDebug: false, saveHistory: true, useCookies: true, requestId: true, verifySsl: true, omitEmptyEquals: true, urlSuggestions: true }, body: { kind: "text", text: { json: "", text: "saved", raw: "", xml: "" }, formData: [], file: null }, defaultHeaders: [{ kind: "accept", enabled: true, value: "*/*" }] };
  const saved = { ...definition, http };
  expect(isCollectionDirty({ saved, draft: structuredClone(saved) })).toBe(false);
  const bodyDraft = { ...saved, http: { ...http, body: { ...http.body, text: { ...http.body.text, text: "changed" } } } };
  expect(isCollectionDirty({ saved, draft: bodyDraft })).toBe(true);
  expect(isCollectionDirty({ saved, draft: { ...saved, http: { ...http, defaultHeaders: [{ kind: "accept", enabled: true, value: "application/json" }] } } })).toBe(true);
  const large = { ...saved, http: { ...http, body: { ...http.body, text: { ...http.body.text, text: "x".repeat(2 * 1024 * 1024) } } } };
  expect(collectionDraftsFit(Array.from({ length: 4 }, () => ({ saved: large, draft: large })))).toBe(false);
  const [refreshed] = refreshCollectionTabs([{ saved, draft: bodyDraft }], [changed], result);
  expect(refreshed?.draft.http?.body.text.text).toBe("changed");
});
