import { describe, expect, it, vi } from "vitest";
import { closeQueryHandle, queryRejectedBeforeExecution, releaseQuerySession, saveOutcomeIsUncertain } from "./query-lifecycle";

const handle = () => ({ sessionId: "session" as string | null, opened: null, stopping: false, cancelRequested: false });
describe("query session recovery", () => {
  it("releases a pending open and forgets its settled promise", async () => {
    const state = { ...handle(), sessionId: null, opened: Promise.resolve({ id: "opened", connectionId: "connection", tabId: "tab", database: null }) };
    const release = vi.fn().mockResolvedValue(null);
    await releaseQuerySession(state, release);
    expect(release).toHaveBeenCalledExactlyOnceWith("opened");
    expect(state.sessionId).toBeNull(); expect(state.opened).toBeNull();
    await releaseQuerySession(state, release);
    expect(release).toHaveBeenCalledTimes(1);
  });
  it("allows closing a tab after the backend has already removed its session", async () => {
    const state = handle();
    await expect(closeQueryHandle(state, vi.fn().mockRejectedValue({ code: "database.stale_session" }))).resolves.toBeUndefined();
    expect(state).toEqual({ sessionId: null, opened: null, stopping: false, cancelRequested: false });
  });
  it("resets disabled controls and retains ownership when close fails, so it can be retried", async () => {
    const state = handle(); const release = vi.fn().mockRejectedValueOnce({ code: "database.timeout" }).mockResolvedValue(null);
    await expect(closeQueryHandle(state, release)).rejects.toEqual({ code: "database.timeout" });
    expect(state.sessionId).toBe("session"); expect(state.stopping).toBe(false); expect(state.cancelRequested).toBe(false);
    await closeQueryHandle(state, release);
    expect(state.sessionId).toBeNull(); expect(release).toHaveBeenCalledTimes(2);
  });
  it("does not treat a definite conflict or stale session as an unconfirmed write", () => {
    for (const code of ["database.conflict", "database.schema_changed", "database.stale_session", "database.invalid_input", "database.busy"]) expect(saveOutcomeIsUncertain({ code })).toBe(false);
    expect(queryRejectedBeforeExecution({ code: "database.conflict" })).toBe(true);
    expect(queryRejectedBeforeExecution({ code: "database.execution_unknown" })).toBe(false);
    expect(saveOutcomeIsUncertain({ code: "database.execution_unknown" })).toBe(true);
    expect(saveOutcomeIsUncertain(new Error("transport disconnected"))).toBe(true);
  });
  it("handles an already closed opening status without sending another close", async () => {
    const state = { ...handle(), sessionId: null, opened: Promise.reject({ code: "database.stale_session" }) };
    const release = vi.fn();
    await closeQueryHandle(state, release);
    expect(release).not.toHaveBeenCalled(); expect(state.opened).toBeNull(); expect(state.stopping).toBe(false);
  });
});
