import { describe, expect, it } from "vitest";
import { cloudCursor, sessionNeedsEditor } from "./handoff";
import { createLibraryMock } from "./library-mock";
import type { CloudDocument, CloudLibrary } from "../../lib/ipc/bindings";

function fixture() {
  const host = createLibraryMock();
  const { id } = host.invoke("get_cloud_library") as CloudLibrary;
  const doc = host.invoke("create_cloud_document", {
    request: { parentId: null, name: "fixture.md", kind: "markdown" },
  }) as CloudDocument;
  return { host, id, doc };
}

describe("cloud view reattachment", () => {
  it("matches both the durable revision and the waiting-for-sync mode", () => {
    const { doc } = fixture();
    const cursor = cloudCursor(null, doc);
    cursor.anchor = 5; cursor.head = 10; cursor.scrollTop = 40;
    expect(cloudCursor(cursor, doc)).toBe(cursor);
    expect(cloudCursor(cursor, { ...doc, waitingForSync: true }).head).toBeNull();
    expect(cloudCursor(cursor, { ...doc, meta: { ...doc.meta, revision: "changed" } }).scrollTop).toBe(0);
    expect(cloudCursor(cursor, { ...doc, meta: { ...doc.meta, id: "other" } }).anchor).toBeNull();
  });

  it("allows a pristine heavy editor to detach, while preserving interactions, IME and undo", () => {
    const { doc } = fixture();
    const noHistory = { canUndo: false, canRedo: false };
    expect(sessionNeedsEditor(doc, false, true, noHistory, false, false)).toBe(false);
    expect(sessionNeedsEditor(doc, true, true, noHistory, false, false)).toBe(true);
    expect(sessionNeedsEditor(doc, true, false, noHistory, false, false)).toBe(false);
    expect(sessionNeedsEditor(doc, false, false, noHistory, true, false)).toBe(true);
    expect(sessionNeedsEditor(doc, false, false, { ...noHistory, canRedo: true }, false, false)).toBe(true);
  });

  it("checks library identity and restores without recording a new visit", () => {
    const { host, id, doc } = fixture();
    const read = (libraryId: string) => host.invoke("resolve_cloud_view", { libraryId, id: doc.meta.id });
    const list = () => host.invoke("list_cloud_documents", { request: {
      deleted: false, search: "", allDocuments: true, expandedIds: null, offset: 0, parentId: null,
    } });
    const before = list();
    expect(() => read("wrong")).toThrow();
    expect(read(id)).toEqual(doc);
    expect(list()).toEqual(before);
  });
});

it("keeps one upload per key and never replays selection after a window is replaced", () => {
  const { host, id: libraryId } = fixture();
  host.selectUpload([{ name: "local-fixture.txt", kind: "text", content: "fixture", parentIndex: null }]);
  const key = { id: crypto.randomUUID(), token: crypto.randomUUID() };
  const request = { kind: "cloudUpload", request: { libraryId, request: { parentId: null, directory: false } } };
  host.invoke("start_settings_operation", { key, request });
  const snapshot = host.invoke("read_settings_operation", { key });
  expect(snapshot).toMatchObject({ status: "completed", result: { kind: "cloudUpload", value: {
    progress: { completed: 1, failed: 0, uploaded: 1 },
  } } });
  host.invoke("start_settings_operation", { key, request });
  expect(host.invoke("read_settings_operation", { key })).toEqual(snapshot);
  expect(host.documents.size).toBe(2);
  expect(() => host.invoke("read_settings_operation", { key: { ...key, token: "other" } })).toThrow();
});

it("retains failed batch targets and reads the same report without copying twice", () => {
  const { host, id: libraryId, doc } = fixture();
  const second = host.invoke("create_cloud_document", {
    request: { parentId: null, name: "second.md", kind: "markdown" },
  }) as CloudDocument;
  const rules = [doc, second].map(item => ({ id: item.meta.id, selected: true, expectedRevision: item.meta.revision }));
  const key = { id: crypto.randomUUID(), token: crypto.randomUUID() };
  const request = { kind: "cloudBatch", request: { libraryId, request: {
    operationId: crypto.randomUUID(), action: { type: "copy" }, rules,
  } } };
  host.failBatchItem(second.meta.id);
  host.invoke("start_settings_operation", { key, request });
  const snapshot = host.invoke("read_settings_operation", { key });
  expect(snapshot).toMatchObject({ result: { kind: "cloudBatch", value: { report: { items: [
    { id: doc.meta.id, error: null },
    { id: second.meta.id, resultId: null, error: { code: "cloud_document.fixture_error" } },
  ] } } } });
  host.invoke("start_settings_operation", { key, request });
  expect(host.invoke("read_settings_operation", { key })).toEqual(snapshot);
  expect(host.documents.size).toBe(3);
});
