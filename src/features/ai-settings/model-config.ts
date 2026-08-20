import type {
  AiModelCategory,
  AiModelConfig,
  AiModelPurpose,
  AiModel,
  ExtraBodyParameter,
  ExtraBodyValueType,
  JsonValue,
  CreateAiModelRequest,
} from "../../lib/ipc/bindings";

export const categoryLabels: Record<AiModelCategory, string> = {
  text: "文本模型",
  image: "图像模型",
  multimodal: "多模态模型",
  embedding: "向量模型",
  reranker: "重排序模型",
};

export const purposeLabels: Record<AiModelPurpose, string> = {
  chat: "对话",
  imageGeneration: "图像生成",
  embedding: "向量",
  rerank: "重排序",
};

export const extraBodyValueTypes: readonly ExtraBodyValueType[] = [
  "text",
  "number",
  "boolean",
  "json",
  "singleSelect",
  "multiSelect",
];

export const extraBodyValueTypeLabels: Record<ExtraBodyValueType, string> = {
  text: "文本",
  number: "数字",
  boolean: "布尔值",
  json: "JSON",
  singleSelect: "单选",
  multiSelect: "多选",
};

export type ExtraBodyParameterDraft = {
  key: string;
  description: string;
  valueType: ExtraBodyValueType;
  optionsText: string;
  defaultText: string;
  defaultBoolean: boolean;
  defaultMulti: string[];
};

export type ModelDropPosition = "before" | "after";

export type ModelDropOrder = {
  purpose: AiModelPurpose;
  orderedModelIds: string[];
};

export function createDefaultModelConfig(): AiModelConfig {
  return {
    schemaVersion: 1,
    capabilities: {
      supportsVision: false,
      supportsStructuredOutput: false,
      supportsFunctionCalling: false,
    },
    contextWindow: null,
    generation: {
      maxTokens: null,
      temperature: null,
      topP: null,
      frequencyPenalty: null,
      presencePenalty: null,
    },
    thinking: { enabled: null, budgetTokens: null, effort: null },
    supportedReasoningEfforts: [],
    builtInTools: [],
    embeddingDimensions: [],
    staticExtraBody: {},
    extraBodyRules: [],
    extraBodyParameters: [],
  };
}

export function createRemoteModelRequest(
  providerId: string,
  modelId: string,
): CreateAiModelRequest {
  return {
    providerId,
    modelId,
    displayName: modelId,
    category: "text",
    isDefault: false,
    config: createDefaultModelConfig(),
  };
}

export function configuredRemoteModelIds(
  models: readonly Pick<AiModel, "providerId" | "modelId">[],
  providerId: string,
): Set<string> {
  return new Set(
    models
      .filter((model) => model.providerId === providerId)
      .map((model) => model.modelId),
  );
}

export function categoryPurpose(category: AiModelCategory): AiModelPurpose {
  switch (category) {
    case "text":
    case "multimodal":
      return "chat";
    case "image":
      return "imageGeneration";
    case "embedding":
      return "embedding";
    case "reranker":
      return "rerank";
  }
}

export function modelOrderAfterDrop(
  models: readonly Pick<AiModel, "id" | "purpose" | "sortOrder">[],
  draggedModelId: string,
  targetModelId: string,
  position: ModelDropPosition,
): ModelDropOrder | null {
  if (draggedModelId === targetModelId) return null;
  const draggedModel = models.find((model) => model.id === draggedModelId);
  const targetModel = models.find((model) => model.id === targetModelId);
  if (!draggedModel || !targetModel || draggedModel.purpose !== targetModel.purpose) return null;

  const currentOrder = models
    .filter((model) => model.purpose === draggedModel.purpose)
    .sort((left, right) => left.sortOrder - right.sortOrder)
    .map((model) => model.id);
  const nextOrder = currentOrder.filter((modelId) => modelId !== draggedModelId);
  const targetIndex = nextOrder.indexOf(targetModelId);
  if (targetIndex < 0) return null;
  nextOrder.splice(position === "after" ? targetIndex + 1 : targetIndex, 0, draggedModelId);
  if (nextOrder.every((modelId, index) => modelId === currentOrder[index])) return null;
  return { purpose: draggedModel.purpose, orderedModelIds: nextOrder };
}

export function parseJsonValue(value: string, label: string): JsonValue {
  try {
    return JSON.parse(value) as JsonValue;
  } catch {
    throw new Error(`${label} 必须是有效 JSON`);
  }
}

export function parseDimensions(value: string): number[] {
  if (!value.trim()) return [];
  const dimensions = value
    .split(/[,，\s]+/)
    .filter(Boolean)
    .map((entry) => Number(entry));
  if (dimensions.some((entry) => !Number.isSafeInteger(entry) || entry <= 0)) {
    throw new Error("向量维度必须是以逗号分隔的正整数");
  }
  return [...new Set(dimensions)].sort((left, right) => left - right);
}

export function optionalNumber(value: string): number | null {
  if (!value.trim()) return null;
  const parsed = Number(value);
  if (!Number.isFinite(parsed)) throw new Error("数值参数格式无效");
  return parsed;
}

export function newExtraBodyParameterDraft(): ExtraBodyParameterDraft {
  return {
    key: "",
    description: "",
    valueType: "text",
    optionsText: "",
    defaultText: "",
    defaultBoolean: false,
    defaultMulti: [],
  };
}

export function extraBodyParameterToDraft(
  parameter: ExtraBodyParameter,
): ExtraBodyParameterDraft {
  const defaultText = (() => {
    if (parameter.valueType === "text" || parameter.valueType === "singleSelect") {
      return typeof parameter.defaultValue === "string" ? parameter.defaultValue : "";
    }
    if (parameter.valueType === "number") return String(parameter.defaultValue);
    if (parameter.valueType === "json") return JSON.stringify(parameter.defaultValue, null, 2);
    return "";
  })();
  return {
    key: parameter.key,
    description: parameter.description,
    valueType: parameter.valueType,
    optionsText: parameter.options.join("\n"),
    defaultText,
    defaultBoolean:
      parameter.valueType === "boolean" && typeof parameter.defaultValue === "boolean"
        ? parameter.defaultValue
        : false,
    defaultMulti:
      parameter.valueType === "multiSelect" && Array.isArray(parameter.defaultValue)
        ? parameter.defaultValue.filter((value): value is string => typeof value === "string")
        : [],
  };
}

export function changeExtraBodyParameterType(
  draft: ExtraBodyParameterDraft,
  valueType: ExtraBodyValueType,
): ExtraBodyParameterDraft {
  return {
    ...draft,
    valueType,
    optionsText: "",
    defaultText: valueType === "json" ? "{}" : "",
    defaultBoolean: false,
    defaultMulti: [],
  };
}

export function parseExtraBodyOptions(value: string): string[] {
  const options = value
    .split(/\r?\n/)
    .map((option) => option.trim())
    .filter(Boolean);
  if (options.length === 0) throw new Error("单选或多选参数至少需要一个选项");
  if (options.length > 64) throw new Error("单个参数最多支持 64 个选项");
  if (new Set(options).size !== options.length) throw new Error("参数选项不能重复");
  return options;
}

export function extraBodyDraftToParameter(
  draft: ExtraBodyParameterDraft,
): ExtraBodyParameter {
  const key = draft.key.trim();
  if (!key) throw new Error("每个 extra_body 参数都需要填写键");
  const options =
    draft.valueType === "singleSelect" || draft.valueType === "multiSelect"
      ? parseExtraBodyOptions(draft.optionsText)
      : [];
  let defaultValue: JsonValue;
  switch (draft.valueType) {
    case "text":
      defaultValue = draft.defaultText;
      break;
    case "number": {
      if (!draft.defaultText.trim()) throw new Error(`参数 ${key} 需要设置数字默认值`);
      const value = Number(draft.defaultText);
      if (!Number.isFinite(value)) throw new Error(`参数 ${key} 的默认值必须是数字`);
      defaultValue = value;
      break;
    }
    case "boolean":
      defaultValue = draft.defaultBoolean;
      break;
    case "json":
      defaultValue = parseJsonValue(draft.defaultText, `参数 ${key} 的默认值`);
      break;
    case "singleSelect":
      if (!options.includes(draft.defaultText)) throw new Error(`参数 ${key} 需要选择有效默认值`);
      defaultValue = draft.defaultText;
      break;
    case "multiSelect":
      if (draft.defaultMulti.some((value) => !options.includes(value))) {
        throw new Error(`参数 ${key} 的多选默认值无效`);
      }
      defaultValue = [...new Set(draft.defaultMulti)];
      break;
  }
  return {
    key,
    description: draft.description.trim(),
    valueType: draft.valueType,
    options,
    defaultValue,
  };
}
