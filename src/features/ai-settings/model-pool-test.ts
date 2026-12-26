import type { AiModel } from "../../lib/ipc/bindings";
import { errorMessage } from "./ipc";
import { categorySupportsModelTest } from "./model-config";

export function selectedTestModels<T extends Pick<AiModel, "id" | "category">>(
  filtered: readonly T[],
  excluded: ReadonlySet<string>,
) {
  return filtered.filter(model => categorySupportsModelTest(model.category) && !excluded.has(model.id));
}

// Match the host's MAX_CONCURRENT_MODEL_TESTS. Waiting in the host consumes probe time.
const testSlots = 2;

export async function runModelPoolTest(
  models: readonly Pick<AiModel, "id" | "category">[],
  probe: (id: string) => Promise<unknown>,
  signal: AbortSignal,
  onResult: (id: string, failure: string | null) => void,
) {
  const queue = models.filter(model => categorySupportsModelTest(model.category));
  const remaining = queue.values();
  let failed = 0;
  let completed = 0;
  async function worker() {
    while (!signal.aborted) {
      const next = remaining.next();
      if (next.done) return;
      const { id } = next.value;
      let failure = null;
      try {
        await probe(id);
      } catch (error) {
        failure = errorMessage(error);
      }
      if (signal.aborted) return;
      if (failure !== null) failed++;
      completed++;
      onResult(id, failure);
    }
  }
  await Promise.all(Array.from({ length: testSlots }, worker));
  return { completed, failed, skipped: models.length - queue.length };
}
