import { describe, expect, it } from "vitest";

import {
  defaultImageGenerationOptions,
  imageGenerationControls,
  selectedImageGenerationOption,
  updateImageGenerationOption,
} from "./image-generation-options";

describe("image generation options", () => {
  it("exposes the image controls in the expected order", () => {
    expect(imageGenerationControls.map((control) => control.label)).toEqual([
      "质量",
      "格式",
      "数量",
    ]);
  });

  it("updates a selected option and rejects an invalid count", () => {
    const highQuality = updateImageGenerationOption(
      defaultImageGenerationOptions,
      "quality",
      "high",
    );
    expect(selectedImageGenerationOption(highQuality, "quality")).toEqual(["high"]);
    expect(updateImageGenerationOption(highQuality, "count", "5")).toBe(highQuality);
    expect(updateImageGenerationOption(highQuality, "count", "4").count).toBe(4);
  });
});
