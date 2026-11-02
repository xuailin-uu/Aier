// React 19 development tracks retain serialized props in the browser's native
// User Timing buffer. Bound that diagnostic buffer before mounting the app.
export const DEVELOPMENT_REACT_TIMING_LIMIT = 1_024;
export const DEVELOPMENT_REACT_TIMING_METADATA_BYTES = 4_096;

type TimingPerformance = Pick<Performance, "measure" | "clearMeasures">;
type MeasureArguments = Parameters<Performance["measure"]>;
const installed = new WeakMap<TimingPerformance, () => void>();
const noop = () => undefined;

function record(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined;
}

function reactOptions(args: MeasureArguments): PerformanceMeasureOptions | undefined {
  if (typeof args[0] !== "string" || !record(args[1])) return undefined;
  const options = args[1] as PerformanceMeasureOptions;
  const detail = record(options.detail);
  const metadata = record(detail?.devtools);
  // These are the two tracks emitted by the project's pinned React 19.2.8.
  if (!metadata || metadata.track !== "Components ⚛" && metadata.trackGroup !== "Scheduler ⚛") return undefined;
  const safe: Record<string, string> = {};
  for (const [field, limit] of [["color", 32], ["track", 96], ["trackGroup", 96], ["tooltipText", 256]] as const) {
    const value = metadata[field];
    if (typeof value === "string") safe[field] = value.slice(0, limit);
  }
  // Keep timing/color/track information; do not persist arbitrary changed-prop
  // values or stacks. With the 128-unit name, serialized metadata is < 4 KiB.
  return { ...options, detail: { devtools: safe } };
}

export function installReactPerformanceBudget(target: TimingPerformance = performance): () => void {
  const existing = installed.get(target);
  if (existing) return existing;
  if (typeof target?.measure !== "function" || typeof target.clearMeasures !== "function") return noop;
  const original = target.measure;
  const descriptor = Object.getOwnPropertyDescriptor(target, "measure");
  const clear = target.clearMeasures.bind(target);
  const names = new Set<string>();
  let count = 0;
  const release = () => { for (const name of names) clear(name); names.clear(); count = 0; };
  const boundedMeasure: Performance["measure"] = (...args) => {
    const options = reactOptions(args);
    if (!options) return original.apply(target, args);
    if (count >= DEVELOPMENT_REACT_TIMING_LIMIT) release();
    const next = [...args] as MeasureArguments;
    next[0] = args[0].slice(0, 128);
    next[1] = options;
    const entry = original.apply(target, next);
    names.add(next[0]); count++;
    return entry;
  };
  try {
    Object.defineProperty(target, "measure", {
      configurable: descriptor?.configurable ?? true,
      enumerable: descriptor?.enumerable ?? false,
      writable: descriptor && "writable" in descriptor ? descriptor.writable : true,
      value: boundedMeasure,
    });
  } catch { return noop; }
  let disposed = false;
  const dispose = () => {
    if (disposed) return;
    disposed = true;
    release(); installed.delete(target);
    if (target.measure !== boundedMeasure) return;
    if (descriptor) Object.defineProperty(target, "measure", descriptor);
    else Reflect.deleteProperty(target, "measure");
  };
  installed.set(target, dispose);
  return dispose;
}
