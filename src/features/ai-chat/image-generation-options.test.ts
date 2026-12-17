import { describe, expect, it } from "vitest";

import {
  defaultImageGenerationOptions,
  imageGenerationControls,
  imageControlsFor,
  resolveImageModel,
  selectedImageGenerationOption,
  updateImageGenerationOption,
} from "./image-generation-options";

describe("image generation options", () => {
  it("prefers an explicit image model and never silently replaces a removed selection", () => {
    const models = [{ id: "gemini", isDefault: false }, { id: "gpt", isDefault: true }];
    expect(resolveImageModel(models, null)?.id).toBe("gpt");
    expect(resolveImageModel(models, "gemini")?.id).toBe("gemini");
    expect(resolveImageModel(models.slice(1), "gemini")).toBeNull();
    expect(resolveImageModel([], null)).toBeNull();
  });

  it("exposes the image controls in the expected order", () => {
    expect(imageGenerationControls.map((control) => control.label)).toEqual([
      "质量",
      "格式",
      "数量",
    ]);
  });

  it("isolates Google choices from GPT and restores model defaults", () => {
    expect(imageControlsFor("gemini", []).map(item => item.controlId)).toEqual(["aspectRatio", "imageSize", "count"]);
    expect(imageControlsFor("custom", []).map(item => item.controlId)).toEqual(["count"]);
    expect(imageControlsFor("openAi", ["quality", "output_format"]).map(item => item.controlId)).toEqual(["count"]);
    const ratio = updateImageGenerationOption(defaultImageGenerationOptions, "aspectRatio", "16:9");
    const options = updateImageGenerationOption(ratio, "imageSize", "2K");
    expect(options.aspectRatio).toBe("16:9");
    expect(options.imageSize).toBe("2K");
    expect(updateImageGenerationOption(options, "imageSize", "default").imageSize).toBeNull();
    expect(defaultImageGenerationOptions.aspectRatio).toBeNull();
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
