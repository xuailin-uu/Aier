import { describe, expect, it } from "vitest";

import { lobeIconOptions } from "./AiEntityIcon";

describe("LobeHub icon catalog", () => {
  it("discovers the complete installed Mono icon set", () => {
    expect(lobeIconOptions).toHaveLength(321);
    expect(lobeIconOptions).toEqual(
      expect.arrayContaining(["Ace", "Anthropic", "OpenAI", "YouMind", "Zhipu"]),
    );
  });
});
