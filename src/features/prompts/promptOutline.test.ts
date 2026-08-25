import { describe, expect, it } from "vitest";

import { activeOutlineIndexForScroll } from "./promptOutline";

describe("activeOutlineIndexForScroll", () => {
  it("returns the last heading above the activation line", () => {
    expect(activeOutlineIndexForScroll([-120, 18, 240], 40)).toBe(1);
  });

  it("returns null before the first heading reaches the activation line", () => {
    expect(activeOutlineIndexForScroll([64, 280], 40)).toBeNull();
  });

  it("keeps the final heading active after it scrolls past the activation line", () => {
    expect(activeOutlineIndexForScroll([-480, -220, -16], 40)).toBe(2);
  });

  it("returns null for an outline without headings", () => {
    expect(activeOutlineIndexForScroll([], 40)).toBeNull();
  });
});
