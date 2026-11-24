// A started event begins the host's snapshot under the same lock as subsequent events.
export class ChatStreamSequence {
  private readonly tasks = new Map<string, { last: number; waiting: boolean }>();

  accept(taskId: string, sequence: number, started: boolean): "deliver" | "ignore" | "resubscribe" {
    const state = this.tasks.get(taskId);
    if (state && sequence <= state.last) return "ignore";
    if (started) {
      this.tasks.set(taskId, { last: sequence, waiting: false });
      return "deliver";
    }
    if (!state || state.waiting) return "ignore";
    if (sequence !== state.last + 1) {
      state.waiting = true;
      return "resubscribe";
    }
    state.last = sequence;
    return "deliver";
  }

  finish(taskId: string) {
    this.tasks.delete(taskId);
  }
}
