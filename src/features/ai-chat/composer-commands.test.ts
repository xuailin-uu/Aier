import { describe, expect, it } from "vitest";

import {
  composerCommandQuery,
  matchingComposerCommands,
} from "./composer-commands";

describe("composer commands", () => {
  it("opens only for a slash-prefixed command fragment", () => {
    expect(composerCommandQuery("/")).toBe("");
    expect(composerCommandQuery("/生")).toBe("生");
    expect(composerCommandQuery("普通消息")).toBeNull();
    expect(composerCommandQuery("/image prompt")).toBeNull();
  });

  it("matches commands by trigger, label, and future-facing keywords", () => {
    expect(matchingComposerCommands("image").map((command) => command.id)).toEqual([
      "imageGeneration",
    ]);
    expect(matchingComposerCommands("绘图").map((command) => command.id)).toEqual([
      "imageGeneration",
    ]);
    expect(matchingComposerCommands("missing")).toEqual([]);
  });

  it("allows reference images for image editing", () => {
    expect(matchingComposerCommands("image")[0]?.allowsAttachments).toBe(true);
  });
});
