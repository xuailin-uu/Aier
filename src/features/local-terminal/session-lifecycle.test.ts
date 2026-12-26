import { describe, expect, it } from "vitest";

import { createSessionDirectoryTracker, trackPaneRelease, waitForPaneRelease } from "./session-lifecycle";

describe("terminal pane lifecycle", () => {
  it("waits for the previous session release before allowing a replacement", async () => {
    const paneId = crypto.randomUUID();
    let finishRelease: (() => void) | undefined;
    const release = new Promise<void>((resolve) => {
      finishRelease = resolve;
    });
    trackPaneRelease(paneId, release);

    let replacementStarted = false;
    const replacement = waitForPaneRelease(paneId).then(() => {
      replacementStarted = true;
    });
    await Promise.resolve();
    expect(replacementStarted).toBe(false);

    finishRelease?.();
    await replacement;
    expect(replacementStarted).toBe(true);
  });

  it("does not deadlock a pane when cleanup reports an error", async () => {
    const paneId = crypto.randomUUID();
    trackPaneRelease(paneId, Promise.reject(new Error("close failed")));

    await expect(waitForPaneRelease(paneId)).resolves.toBeUndefined();
  });

  it("allows a waiting replacement to be cancelled and chained", async () => {
    const paneId = crypto.randomUUID();
    let finishFirstRelease: (() => void) | undefined;
    const firstRelease = new Promise<void>((resolve) => {
      finishFirstRelease = resolve;
    });
    trackPaneRelease(paneId, firstRelease);

    const cancelledReplacement = waitForPaneRelease(paneId);
    trackPaneRelease(paneId, cancelledReplacement);
    const finalReplacement = waitForPaneRelease(paneId);

    finishFirstRelease?.();
    await expect(finalReplacement).resolves.toBeUndefined();
  });
});

describe("terminal directory tracking", () => {
  it("confirms the first SSH prompt once and ignores late startup data", () => {
    const changes: string[] = [];
    const track = createSessionDirectoryTracker("/home", true, (cwd) => changes.push(cwd));
    track("/home", "initial");
    track(null, "shell");
    track("/home", "shell");
    track("/home", "shell");
    track("/tmp", "shell");
    track("/home", "initial");
    track("/tmp", "shell");
    track("/home", "shell");
    expect(changes).toEqual(["/home", "/tmp", "/home"]);
  });

  it("keeps local and reconnected sessions independent", () => {
    const changes: string[] = [];
    const notify = (cwd: string) => changes.push(cwd);
    createSessionDirectoryTracker("/home", false, notify)("/home", "shell");
    createSessionDirectoryTracker("/home", true, notify)("/home", "shell");
    createSessionDirectoryTracker("/home", true, notify)("/home", "shell");
    expect(changes).toEqual(["/home", "/home"]);
  });
});
