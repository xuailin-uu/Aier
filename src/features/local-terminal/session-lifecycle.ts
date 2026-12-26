const paneReleaseBarriers = new Map<string, Promise<void>>();

export async function waitForPaneRelease(paneId: string): Promise<void> {
  const barrier = paneReleaseBarriers.get(paneId);
  if (barrier) await barrier;
}

export function trackPaneRelease(paneId: string, release: Promise<unknown>): void {
  const previous = paneReleaseBarriers.get(paneId) ?? Promise.resolve();
  const barrier = previous
    .then(
      () => release,
      () => release,
    )
    .then(
      () => undefined,
      () => undefined,
    );
  paneReleaseBarriers.set(paneId, barrier);
  void barrier.finally(() => {
    if (paneReleaseBarriers.get(paneId) === barrier) {
      paneReleaseBarriers.delete(paneId);
    }
  });
}

export function createSessionDirectoryTracker(
  previous: string | null,
  remote: boolean,
  onChange: (cwd: string) => void,
) {
  let current = previous;
  let confirmed = false;
  return (cwd: string | null, source: "initial" | "shell") => {
    if (!cwd || (confirmed && source === "initial")) return;
    // Even an unchanged first SSH prompt confirms that the shell hook works.
    const firstRemotePrompt = remote && !confirmed && source === "shell";
    if (source === "shell") confirmed = true;
    if (!firstRemotePrompt && current === cwd) return;
    current = cwd;
    onChange(cwd);
  };
}
