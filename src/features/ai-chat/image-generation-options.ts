import type {
  AiImageGenerationFormat,
  AiImageGenerationOptions,
  AiImageGenerationQuality,
} from "../../lib/ipc/bindings";
import type { ExtraBodyControl } from "./extra-body-controls";

export type ImageGenerationControlId = "quality" | "outputFormat" | "count";

export const defaultImageGenerationOptions: Required<AiImageGenerationOptions> = {
  quality: "auto",
  outputFormat: "png",
  count: 1,
};

export const imageGenerationQualityOptions: Array<{
  id: AiImageGenerationQuality;
  label: string;
}> = [
  { id: "auto", label: "自动" },
  { id: "low", label: "低" },
  { id: "medium", label: "中" },
  { id: "high", label: "高" },
];

export const imageGenerationControls: readonly ExtraBodyControl[] = [
  {
    controlId: "quality",
    label: "质量",
    mode: "single",
    options: imageGenerationQualityOptions,
    defaultSelectedItemIds: [defaultImageGenerationOptions.quality],
  },
  {
    controlId: "outputFormat",
    label: "格式",
    mode: "single",
    options: [
      { id: "png", label: "PNG" },
      { id: "jpeg", label: "JPEG" },
      { id: "webp", label: "WebP" },
    ],
    defaultSelectedItemIds: [defaultImageGenerationOptions.outputFormat],
  },
  {
    controlId: "count",
    label: "数量",
    mode: "single",
    options: [1, 2, 3, 4].map((count) => ({ id: String(count), label: `${count} 张` })),
    defaultSelectedItemIds: [String(defaultImageGenerationOptions.count)],
  },
];

export function selectedImageGenerationOption(
  options: Required<AiImageGenerationOptions>,
  controlId: string,
): string[] {
  switch (controlId) {
    case "quality":
      return [options.quality];
    case "outputFormat":
      return [options.outputFormat];
    case "count":
      return [String(options.count)];
    default:
      return [];
  }
}

export function updateImageGenerationOption(
  options: Required<AiImageGenerationOptions>,
  controlId: string,
  selectedItemId: string | undefined,
): Required<AiImageGenerationOptions> {
  if (!selectedItemId) return options;
  switch (controlId) {
    case "quality":
      return { ...options, quality: selectedItemId as AiImageGenerationQuality };
    case "outputFormat":
      return { ...options, outputFormat: selectedItemId as AiImageGenerationFormat };
    case "count": {
      const count = Number(selectedItemId);
      return Number.isInteger(count) && count >= 1 && count <= 4
        ? { ...options, count }
        : options;
    }
    default:
      return options;
  }
}
