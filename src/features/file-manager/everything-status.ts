import type { QueryClient } from "@tanstack/react-query";
import { commands, events } from "../../lib/ipc/bindings";
import { fileCommandData } from "./ipc";

export const everythingStatusQueryKey = ["everything-status"] as const;

export function observeEverythingStatus(client: QueryClient, focusTarget: EventTarget = window) {
  let disposed = false;
  let sequence = 0;
  let rechecking = false;
  const listener = events.everythingStatusChanged.listen(({ payload }) => {
    if (disposed || payload.sequence <= sequence) return;
    sequence = payload.sequence;
    // Notifications already contain the authoritative state. Refetching here
    // re-enters the probe and produces another checking/ready notification loop.
    void client.cancelQueries({ queryKey: everythingStatusQueryKey, exact: true }).then(() => {
      if (!disposed && payload.sequence === sequence) client.setQueryData(everythingStatusQueryKey, payload.status);
    });
  }).catch(() => () => undefined);
  const focus = () => {
    if (disposed || rechecking) return;
    rechecking = true;
    const before = sequence;
    void fileCommandData(commands.getEverythingStatus(true)).then(status => {
      if (!disposed && before === sequence) client.setQueryData(everythingStatusQueryKey, status);
    }).catch(() => undefined).finally(() => { rechecking = false; });
  };
  focusTarget.addEventListener("focus", focus);
  return () => {
    if (disposed) return; disposed = true;
    focusTarget.removeEventListener("focus", focus);
    void listener.then(unlisten => unlisten());
  };
}
