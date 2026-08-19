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
