import { describe, expect, it, vi } from "vitest";
import type { CloudDocument, SaveCloudDocumentRequest } from "../../lib/ipc/bindings";
import { DocumentAutosave, DocumentSaveSession } from "./save-session";

const document: CloudDocument = {
  meta: { schemaVersion: 1, id: "document", parentId: null, name: "unknown.custom", kind: "text", revision: "revision-0", baseRevision: null, contentHash: "hash", contentBytes: 0, encoding: "utf8", copiedFrom: null, lastOperation: null, pinned: false, deleted: false, createdAt: "now", updatedAt: "now" },
  content: "", waitingForSync: false,
};
const saved = (request: SaveCloudDocumentRequest, revision: string): CloudDocument => ({ ...document, content: request.content, meta: { ...document.meta, revision } });

describe("document save session", () => {
  it("serializes saves and coalesces edits while a write is in flight", async () => {
    const writes: SaveCloudDocumentRequest[] = [];
    let finish: (value: CloudDocument) => void = () => { throw new Error("writer not ready"); };
    const session = new DocumentSaveSession(document, (request) => {
      writes.push(request);
      return writes.length === 1 ? new Promise((resolve) => { finish = resolve; }) : Promise.resolve(saved(request, "revision-2"));
    }, () => undefined);
    session.update("first");
    const flush = session.flush();
    await Promise.resolve();
    session.update("second"); session.update("latest");
    expect(session.flush()).toBe(flush);
    expect(writes).toHaveLength(1);
    const first = writes[0];
    if (!first) throw new Error("missing first write");
    finish(saved(first, "revision-1"));
    await flush;
    expect(writes.map((request) => request.content)).toEqual(["first", "latest"]);
    expect(writes[1]?.expectedRevision).toBe("revision-1");
    expect(session.dirty).toBe(false);
    expect(session.document.content).toBe("latest");
  });

  it("preserves the buffer and expected revision after failure for explicit retry", async () => {
    let failure = true;
    const session = new DocumentSaveSession(document, async (request) => {
      if (failure) throw new Error("disk full");
      return saved(request, "revision-1");
    }, () => undefined);
    session.update("unsaved");
    await expect(session.flush()).rejects.toThrow("disk full");
    expect(session.content).toBe("unsaved");
    expect(session.dirty).toBe(true);
    expect(session.document.meta.revision).toBe("revision-0");
    failure = false;
    await session.flush();
    expect(session.dirty).toBe(false);
  });

  it("does not publish after an undo to the persisted buffer and refuses incomplete sync writes", async () => {
    let calls = 0;
    const session = new DocumentSaveSession(document, async (request) => { calls++; return saved(request, "revision-1"); }, () => undefined);
    session.update("change"); session.update(""); await session.flush();
    expect(calls).toBe(0);
    const recovering = new DocumentSaveSession({ ...document, waitingForSync: true }, async () => document, () => undefined);
    expect(() => recovering.update("bad")).toThrow("只读");
  });
});

describe("cloud document autosave", () => {
  it("saves the latest text every three seconds even without a typing pause, then goes idle", async () => {
    vi.useFakeTimers();
    try {
      const writes: SaveCloudDocumentRequest[] = [];
      const session = new DocumentSaveSession(document, async request => {
        writes.push(request);
        return saved(request, "revision-" + writes.length);
      }, () => {});
      const autosave = new DocumentAutosave();
      for (let i = 1; i <= 60; i++) {
        session.update(String(i));
        autosave.schedule(() => { void session.flush(); });
        expect(vi.getTimerCount()).toBe(1);
        await vi.advanceTimersByTimeAsync(100);
      }
      expect(writes.map(({ content }) => content)).toEqual(["30", "60"]);
      expect(writes[1]?.expectedRevision).toBe("revision-1");
      expect(vi.getTimerCount()).toBe(0);
      await vi.advanceTimersByTimeAsync(9_000);
      expect(writes).toHaveLength(2);
    } finally { vi.useRealTimers(); }
  });

  it("cancels the old document deadline when saving immediately or switching documents", () => {
    vi.useFakeTimers();
    try {
      const autosave = new DocumentAutosave();
      const old = vi.fn(), next = vi.fn();
      autosave.schedule(old);
      vi.advanceTimersByTime(2_999);
      autosave.cancel();
      autosave.schedule(next);
      vi.advanceTimersByTime(3_000);
      expect(old).not.toHaveBeenCalled();
      expect(next).toHaveBeenCalledOnce();
      expect(vi.getTimerCount()).toBe(0);
    } finally { vi.useRealTimers(); }
  });
});
