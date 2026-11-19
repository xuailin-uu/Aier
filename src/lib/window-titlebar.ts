type FrameObserver = {
  changed: (integrated: boolean) => void;
  failed: (error: unknown) => void;
};

// One in-flight native change and one latest desired state. Route changes and
// StrictMode cleanup must not restore an old frame over the current layout.
export function createWindowTitlebarController(setDecorations: (decorated: boolean) => Promise<void>) {
  let applied = false;
  let desired = false;
  let running = false;
  let observer: FrameObserver;

  return (integrated: boolean, nextObserver: FrameObserver) => {
    desired = integrated;
    observer = nextObserver;
    observer.changed(applied);
    if (running) return;
    running = true;
    void Promise.resolve().then(async () => {
      try {
        while (applied !== desired) {
          const target = desired;
          await setDecorations(!target);
          applied = target;
          observer.changed(applied);
        }
      } catch (error) {
        // Keep controls for the last confirmed native state; never retry in a loop.
        observer.failed(error);
      } finally {
        running = false;
      }
    });
  };
}
