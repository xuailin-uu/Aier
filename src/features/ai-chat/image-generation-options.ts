import type {
  AiImageGenerationFormat,
  AiImageGenerationOptions,
  AiImageGenerationQuality,
  ImageProtocol,
  AiModel,
} from "../../lib/ipc/bindings";
import type { ExtraBodyControl } from "./extra-body-controls";

export function resolveImageModel<T extends Pick<AiModel, "id" | "isDefault">>(
  models: readonly T[], selectedId: string | null,
): T | null {
  // A removed explicit selection must not send the prompt to another provider.
  if (selectedId !== null) return models.find(model => model.id === selectedId) ?? null;
  return models.find(model => model.isDefault) ?? models[0] ?? null;
}

export const defaultImageGenerationOptions: Required<AiImageGenerationOptions> = {
  quality: "auto",
  outputFormat: "png",
  count: 1,
  aspectRatio: null,
  imageSize: null,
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

function googleChoice(controlId: string, label: string, values: string[]): ExtraBodyControl {
  return {
    controlId, label, mode: "single",
    options: [{ id: "default", label: "模型默认" }, ...values.map(id => ({ id, label: id }))],
    defaultSelectedItemIds: ["default"],
  };
}

const googleControls = [
  googleChoice("aspectRatio", "比例", ["1:1", "4:3", "3:4", "16:9", "9:16", "3:2", "2:3", "4:5", "5:4", "21:9", "1:4", "4:1", "1:8", "8:1"]),
  googleChoice("imageSize", "分辨率", ["512", "1K", "2K", "4K"]),
];

export function imageControlsFor(protocol: ImageProtocol, keys: readonly string[]) {
  if (protocol === "openAi") return imageGenerationControls.filter(control =>
    !(control.controlId === "quality" && keys.includes("quality"))
    && !(control.controlId === "outputFormat" && keys.includes("output_format")));
  const count = imageGenerationControls.filter(control => control.controlId === "count");
  return protocol === "gemini" ? [...googleControls, ...count] : count;
}

export function selectedImageGenerationOption(
  options: Required<AiImageGenerationOptions>,
  controlId: string,
): string[] {
  switch (controlId) {
    case "aspectRatio":
    case "imageSize":
      return [options[controlId] ?? "default"];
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
    case "aspectRatio":
    case "imageSize":
      return { ...options, [controlId]: selectedItemId === "default" ? null : selectedItemId };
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
