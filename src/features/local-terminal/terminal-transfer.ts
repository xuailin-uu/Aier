import { Channel } from "@tauri-apps/api/core";
import { commands, type TerminalTransferSnapshot } from "../../lib/ipc/bindings";
import { commandData } from "./ipc";

export function transferActive(snapshot: TerminalTransferSnapshot | null) {
  const kind = snapshot?.status.kind;
  return kind === "running" || kind === "picking" || kind === "stopping";
}

type View = {
  sessionId: string;
  transferId: string;
  subscriptionId: string;
  update: (snapshot: TerminalTransferSnapshot) => void;
  fail: (error: unknown) => void;
  sequence: number;
};

export class TransferObserver {
  // One invocation and one desired view. A rapid hide/show can coalesce
  // while the earlier subscribe is still awaiting its first snapshot.
  private current: View | null = null;
  private attached: View | null = null;
  private pending = false;
  private frame: number | undefined;
  private previous: string | null | undefined;
  private reported: string | undefined;

  // A new dialog hides the previous operation's result. Remounting that
  // same dialog must still reveal a result published while it was detached.
  restore(snapshot: TerminalTransferSnapshot | null) {
    if (this.previous === undefined) {
      this.previous = snapshot && !transferActive(snapshot) ? snapshot.transferId : null;
    }
    return snapshot?.transferId === this.previous ? null : snapshot;
  }

  claimSent(snapshot: TerminalTransferSnapshot) {
    if (snapshot.receive || snapshot.status.kind !== "completed" || this.reported === snapshot.transferId) return false;
    this.reported = snapshot.transferId;
    return true;
  }

  private clearFrame() {
    if (this.frame !== undefined) cancelAnimationFrame(this.frame);
    this.frame = undefined;
  }

  watch(sessionId: string, transferId: string, update: View["update"], fail: View["fail"]) {
    const view = { sessionId, transferId, update, fail, sequence: 0, subscriptionId: crypto.randomUUID() };
    this.clearFrame();
    this.current = view;
    void this.sync();
    return () => {
      if (this.current !== view) return;
      this.current = null;
      this.clearFrame();
      void this.sync();
    };
  }

  private accept(view: View, snapshot: TerminalTransferSnapshot) {
    if (this.current !== view || snapshot.sessionId !== view.sessionId || snapshot.transferId !== view.transferId ||
        snapshot.sequence <= view.sequence) return;
    view.sequence = snapshot.sequence;
    if (!transferActive(snapshot)) {
      this.clearFrame();
      this.current = null;
    }
    view.update(snapshot);
  }

  private async sync() {
    if (this.pending) return;
    this.pending = true;
    try {
      if (this.attached && this.attached !== this.current) {
        const { sessionId, transferId, subscriptionId } = this.attached;
        this.attached = null;
        // A closed session also releases its one outstanding notification.
        await commands.unsubscribeTerminalTransfer(sessionId, transferId, subscriptionId).catch(() => {});
      }
      const view = this.current;
      if (!view || this.attached || this.frame !== undefined) return;
      this.attached = view;
      const { sessionId, transferId, subscriptionId } = view;
      try {
        // Each arm returns the authoritative snapshot and sends at most
        // one newer snapshot. Either may arrive first; sequence decides.
        const channel = new Channel<TerminalTransferSnapshot>((snapshot) => {
          if (this.attached !== view) return;
          this.attached = null;
          this.accept(view, snapshot);
          if (this.current === view) {
            this.frame = requestAnimationFrame(() => {
              this.frame = undefined;
              void this.sync();
            });
          }
        });
        this.accept(view, await commandData(commands.subscribeTerminalTransfer(sessionId, transferId, subscriptionId, channel)));
      } catch (error) {
        if (this.current === view) {
          this.clearFrame();
          this.current = null;
          view.fail(error);
        }
      }
    } finally {
      this.pending = false;
      if (this.attached !== this.current && this.frame === undefined) void this.sync();
    }
  }
}
