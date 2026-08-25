import { describe, expect, it } from "vitest";

import { lobeIconOptions, lobeIconVariant } from "./AiEntityIcon";

describe("LobeHub icon catalog", () => {
  it("discovers the complete installed brand icon set", () => {
    expect(lobeIconOptions).toHaveLength(321);
    expect(lobeIconOptions).toEqual(
      expect.arrayContaining(["Ace", "Anthropic", "OpenAI", "YouMind", "Zhipu"]),
    );
  });

  it("prefers Color and falls back to a colored Avatar", () => {
    expect(lobeIconVariant("Google")).toBe("color");
    expect(lobeIconVariant("DeepSeek")).toBe("color");
    expect(lobeIconVariant("OpenAI")).toBe("avatar");
    expect(lobeIconVariant("missing-icon")).toBeNull();
  });
});
