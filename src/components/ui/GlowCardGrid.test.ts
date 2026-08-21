import { describe, expect, it } from "vitest";

import { glowVariantForSeed } from "./GlowCardGrid";

describe("glowVariantForSeed", () => {
  it("keeps a card's visual variant stable across renders", () => {
    expect(glowVariantForSeed("prompt-42")).toBe(glowVariantForSeed("prompt-42"));
  });

  it("distributes prompt identifiers across multiple visual variants", () => {
    const variants = new Set(
      Array.from({ length: 24 }, (_, index) => glowVariantForSeed(`prompt-${index}`)),
    );

    expect(variants.size).toBeGreaterThanOrEqual(4);
  });
});
