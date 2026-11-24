import { commands, type AiProjectEntry } from "../../lib/ipc/bindings";
import { commandData } from "../local-terminal/ipc";

/** Serialize native leases even when the user leaves during a directory check. */
export class ProjectEntry {
  private current: { projectId: string; viewId: string; result: Promise<AiProjectEntry | null> } | null = null;
  private owned: string | null = null;
  private pending = Promise.resolve();

  enter(projectId: string, preferredConversationId: string | null, refresh = false, agentOnly = false) {
    if (this.current?.projectId === projectId && !refresh) return this.current.result;
    const viewId = this.current?.projectId === projectId ? this.current.viewId : crypto.randomUUID();
    const result: Promise<AiProjectEntry | null> = this.pending.then(async () => {
      if (this.current?.result !== result) return null;
      if (this.owned !== viewId) await this.release();
      if (this.current?.result !== result) return null;
      try {
        const entry = await commandData(commands.prepareAiChatProject({ projectId, viewId, preferredConversationId, agentOnly }));
        this.owned = viewId;
        return entry;
      } catch (error) {
        if (this.current?.result === result) this.current = null;
        await this.release();
        throw error;
      }
    });
    this.current = { projectId, viewId, result };
    this.pending = result.then(() => undefined, () => undefined);
    return result;
  }

  leave() {
    if (!this.current && !this.owned) return;
    this.current = null;
    this.pending = this.pending.then(() => this.release());
  }

  private async release() {
    const viewId = this.owned;
    this.owned = null;
    if (viewId) {
      // If the WebView disconnects, the native idle deadline still reaps its child.
      await commandData(commands.releaseAiChatProject(viewId)).catch(() => undefined);
    }
  }
}
