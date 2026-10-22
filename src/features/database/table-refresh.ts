// One timer and at most one in-flight refresh. No catch-up or failure retry.
export function startTableRefresh(seconds: number, refresh: () => Promise<boolean>, onError: (error: unknown) => void): () => void {
  if (![5, 10, 30, 60].includes(seconds)) return () => undefined;
  let disposed = false;
  let timer: ReturnType<typeof setTimeout>;
  const schedule = () => { timer = setTimeout(async () => {
    let keepRunning = false;
    try { keepRunning = await refresh(); }
    catch (error) { if (!disposed) onError(error); }
    if (!disposed && keepRunning) schedule();
  }, seconds * 1000); };
  schedule();
  return () => { disposed = true; clearTimeout(timer); };
}
