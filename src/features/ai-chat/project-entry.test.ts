import { afterEach, expect, it, vi } from "vitest";
import { commands, type AiProjectEntry } from "../../lib/ipc/bindings";
import { ProjectEntry } from "./project-entry";

afterEach(() => vi.restoreAllMocks());

it("reuses a pending project entry and releases it before preparing another project", async () => {
  let resolve!: (entry: { status: "ok"; data: AiProjectEntry }) => void;
  const ready = { status: "ok" as const, data: { resume: null } };
  const prepare = vi.spyOn(commands, "prepareAiChatProject")
    .mockImplementationOnce(() => new Promise(done => { resolve = done; }))
    .mockResolvedValue(ready);
  const release = vi.spyOn(commands, "releaseAiChatProject").mockResolvedValue({ status: "ok", data: { ok: true } });
  const page = new ProjectEntry();
  const first = page.enter("a", null);
  expect(page.enter("a", "another")).toBe(first);
  await vi.waitFor(() => expect(prepare).toHaveBeenCalledTimes(1));
  const skipped = page.enter("b", null);
  const latest = page.enter("c", null);
  resolve(ready);
  expect(await skipped).toBeNull();
  await latest;
  expect(prepare.mock.calls.map(([r]) => r.projectId)).toEqual(["a", "c"]);
  expect(release.mock.calls).toEqual([[prepare.mock.calls[0]?.[0].viewId]]);
  page.leave();
  await vi.waitFor(() => expect(release).toHaveBeenCalledTimes(2));
});

it("a failed preflight can be retried and a fresh explicit entry rechecks the restore policy", async () => {
  const prepare = vi.spyOn(commands, "prepareAiChatProject")
    .mockRejectedValueOnce(new Error("invalid config"))
    .mockResolvedValue({ status: "ok", data: { resume: null } });
  vi.spyOn(commands, "releaseAiChatProject").mockResolvedValue({ status: "ok", data: { ok: true } });
  const page = new ProjectEntry();
  await expect(page.enter("p", null)).rejects.toThrow("invalid config");
  await page.enter("p", "first");
  await page.enter("p", "second", true, true);
  expect(prepare.mock.calls[2]?.[0]).toEqual({ projectId: "p", preferredConversationId: "second", agentOnly: true, viewId: prepare.mock.calls[1]?.[0].viewId });
  page.leave();
});
