import { commands } from "../../lib/ipc/bindings";

let transition: Promise<void> = Promise.resolve();
let mounted: { observer: string; close: () => Promise<void> } | undefined;
let lastRelease: { observer: string; done: Promise<void> } | undefined;

export function collectionTransition<T>(run: () => Promise<T>): Promise<T> {
  const result = transition.then(run);
  transition = result.then(() => undefined, () => undefined);
  return result;
}

export function ownCollectionObserver(observer: string, close: () => Promise<void>) {
  const current = { observer, close };
  mounted = current;
  return () => { if (mounted === current) mounted = undefined; };
}

export function shareLastDisconnect(observer: string) {
  if (lastRelease?.observer === observer) return lastRelease.done;
  const done = commands.disconnectApiCollectionRequests(observer).then(result => {
    if (result.status === "error") throw result.error;
  }).catch(error => {
    if (lastRelease?.done === done) lastRelease = undefined;
    throw error;
  });
  lastRelease = { observer, done };
  return done;
}

export function closeCollectionObserver(observer: string) {
  if (mounted?.observer === observer) return mounted.close();
  return collectionTransition(() => shareLastDisconnect(observer));
}
