type CloseGuardDependencies = {
  listen: (close: () => Promise<void>) => Promise<() => void>;
  register: () => Promise<string>;
  release: (token: string) => Promise<void>;
};

// One queue per native window. StrictMode/HMR cleanup must finish before a
// replacement registers, including when the old listen/register IPC is in flight.
export function createWindowCloseGuardLifecycle(dependencies: CloseGuardDependencies) {
  let tail = Promise.resolve();
  return function attach(
    onClose: (token: string) => Promise<void>,
    onReady: () => void,
    onError: (error: unknown) => void,
  ): () => void {
    let disposed = false;
    let closing = false;
    let token: string | undefined;
    let unlisten: (() => void) | undefined;
    const enqueue = (operation: () => Promise<void>) => {
      tail = tail.then(operation).catch((error: unknown) => {
        if (!disposed) onError(error);
      });
    };
    enqueue(async () => {
      if (disposed) return;
      unlisten = await dependencies.listen(async () => {
        if (disposed || closing || !token) return;
        closing = true;
        try { await onClose(token); }
        catch (error) { if (!disposed) onError(error); }
        finally { closing = false; }
      });
      if (disposed) { unlisten(); unlisten = undefined; return; }
      try {
        token = await dependencies.register();
        if (!disposed) onReady();
      } catch (error) {
        unlisten(); unlisten = undefined;
        throw error;
      }
    });
    return () => {
      if (disposed) return;
      disposed = true;
      unlisten?.(); unlisten = undefined;
      enqueue(async () => {
        unlisten?.(); unlisten = undefined;
        if (token) await dependencies.release(token);
      });
    };
  };
}
