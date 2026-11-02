import { describe, expect, it } from "vitest";
import { DEVELOPMENT_REACT_TIMING_LIMIT, DEVELOPMENT_REACT_TIMING_METADATA_BYTES, installReactPerformanceBudget } from "./react-performance-budget";

function fixture() {
  const entries: PerformanceMeasure[] = [];
  const calls: Parameters<Performance["measure"]>[] = [];
  const failure = new Error("invalid native timing");
  const target: Pick<Performance, "measure" | "clearMeasures"> = {
    measure(...args) {
      calls.push(args);
      if (args[0] === "invalid") throw failure;
      const detail: unknown = args[1] && typeof args[1] === "object" ? args[1].detail : null;
      const entry: PerformanceMeasure = { name: args[0], entryType: "measure", startTime: 0, duration: 1, detail, toJSON: () => ({ name: args[0], detail }) };
      entries.push(entry); return entry;
    },
    clearMeasures(name) { for (let i = entries.length - 1; i >= 0; i--) if (name === undefined || entries[i]?.name === name) entries.splice(i, 1); },
  };
  return { target, entries, calls, failure };
}
const component = { start: 0, end: 1, detail: { devtools: { track: "Components ⚛", color: "primary" } } };

describe("React development timing budget", () => {
  it("bounds repeated component and scheduler entries while retaining application timings", () => {
    const { target, entries } = fixture(); const dispose = installReactPerformanceBudget(target);
    target.measure("collection-latency", "start", "end");
    for (let i = 0; i < DEVELOPMENT_REACT_TIMING_LIMIT * 3; i++) {
      target.measure(`component-${i}`, i % 2 ? component : { start: 0, end: 1, detail: { devtools: { trackGroup: "Scheduler ⚛", track: "Blocking" } } });
      expect(entries.length).toBeLessThanOrEqual(DEVELOPMENT_REACT_TIMING_LIMIT + 1);
    }
    expect(entries[0]?.name).toBe("collection-latency"); dispose();
    expect(entries.map(entry => entry.name)).toEqual(["collection-latency"]);
  });

  it("bounds diagnostic metadata and omits large, credential-like changed props", () => {
    const { target, entries } = fixture(); const dispose = installReactPerformanceBudget(target);
    const source = { start: 10, end: 20, detail: { devtools: { track: "Components ⚛", color: "\0".repeat(10000), trackGroup: "\0".repeat(10000), tooltipText: "\0".repeat(10000), properties: [["Authorization", "fixture-private-value" + "x".repeat(2 * 1024 * 1024)]], stackTrace: "private-stack" } } };
    const value = target.measure("\0".repeat(10000), source);
    expect(value.name.length).toBe(128);
    const serialized = JSON.stringify({ name: value.name, detail: value.detail });
    expect(new TextEncoder().encode(serialized).length).toBeLessThan(DEVELOPMENT_REACT_TIMING_METADATA_BYTES);
    expect(serialized).not.toContain("fixture-private-value"); expect(serialized).not.toContain("private-stack");
    expect(source.detail.devtools.tooltipText.length).toBe(10000); expect(entries).toHaveLength(1); dispose();
  });

  it("preserves ordinary overloads, return values and unrelated DevTools tracks", () => {
    const { target, calls, entries } = fixture(); const dispose = installReactPerformanceBudget(target);
    const options = { start: 1, duration: 2, detail: { devtools: { track: "Application" }, payload: "custom" } };
    const result = target.measure("custom", options); target.measure("between", "first", "last");
    expect(result).toBe(entries[0]); expect(result.detail).toBe(options.detail);
    expect(calls).toEqual([["custom", options], ["between", "first", "last"]]); dispose(); expect(entries).toHaveLength(2);
  });

  it("preserves native failures without creating retained records", () => {
    const { target, entries, failure } = fixture(); const dispose = installReactPerformanceBudget(target);
    expect(() => target.measure("invalid", component)).toThrow(failure); expect(entries).toHaveLength(0); dispose();
  });

  it("installs once and restores the method for a subsequent app or HMR lifetime", () => {
    const { target, entries } = fixture(); const original = target.measure;
    const first = installReactPerformanceBudget(target); expect(installReactPerformanceBudget(target)).toBe(first);
    target.measure("first", component); first(); first(); expect(target.measure).toBe(original); expect(entries).toHaveLength(0);
    const second = installReactPerformanceBudget(target); first(); expect(installReactPerformanceBudget(target)).toBe(second);
    target.measure("second", component); second(); expect(target.measure).toBe(original);
  });

  it("keeps a later instrumentation owner when disposed", () => {
    const { target } = fixture(); const dispose = installReactPerformanceBudget(target);
    const replacement: Performance["measure"] = () => { throw new Error("external owner"); };
    target.measure = replacement; dispose(); expect(target.measure).toBe(replacement);
  });

  it("keeps startup usable when the platform method is immutable", () => {
    const { target } = fixture(); Object.freeze(target); const original = target.measure;
    expect(() => installReactPerformanceBudget(target)()).not.toThrow(); expect(target.measure).toBe(original);
  });
});
