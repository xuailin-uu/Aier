import type { CloudDocument, SaveCloudDocumentRequest } from "../../lib/ipc/bindings";

export type SaveState = "saved" | "dirty" | "saving" | "error";
type Persist = (request: SaveCloudDocumentRequest) => Promise<CloudDocument>;

/** One in-flight revision and one latest buffer; stale responses never clear dirty. */
export class DocumentSaveSession {
  private current: CloudDocument;
  private buffer: string;
  private pending: Promise<void> | null = null;
  state: SaveState = "saved";

  constructor(document: CloudDocument, private readonly persist: Persist, private readonly changed: () => void) {
    this.current = document;
    this.buffer = document.content;
  }

  get document() { return this.current; }
  get content() { return this.buffer; }
  get dirty() { return this.buffer !== this.current.content || this.pending !== null; }

  update(content: string) {
    if (this.current.waitingForSync) throw new Error("等待同步文件到齐，当前文档只读");
    this.buffer = content;
    if (!this.pending) this.state = this.dirty ? "dirty" : "saved";
    this.changed();
  }

  flush(): Promise<void> {
    if (this.pending) return this.pending;
    if (!this.dirty) return Promise.resolve();
    this.state = "saving";
    // Assign pending before notifying React or invoking the asynchronous writer.
    this.pending = Promise.resolve().then(async () => {
      try {
        while (this.buffer !== this.current.content) {
          const snapshot = this.buffer;
          const saved = await this.persist({ id: this.current.meta.id, expectedRevision: this.current.meta.revision, content: snapshot });
          this.current = saved;
        }
        this.state = "saved";
      } catch (error) {
        this.state = "error";
        throw error;
      } finally {
        this.pending = null;
        this.changed();
      }
    });
    this.changed();
    return this.pending;
  }
}

// Start a single deadline at the first change. Continuous typing must not
// postpone the save, and clean documents do not need a polling timer.
export class DocumentAutosave {
  private timer: ReturnType<typeof setTimeout> | null = null;

  schedule(save: () => void) {
    if (this.timer !== null) return;
    this.timer = setTimeout(() => {
      this.timer = null;
      save();
    }, 3_000);
  }

  cancel() {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }
}
