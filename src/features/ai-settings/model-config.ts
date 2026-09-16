import type {
  AiModelCategory,
  AiModelConfig,
  AiModelPurpose,
  AiModel,
  ExtraBodyArraySelectionMode,
  ExtraBodySingleSelectionOutput,
  ExtraBodyParameter,
  ExtraBodyValue,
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
  "string",
  "integer",
  "number",
  "boolean",
  "object",
  "array",
];

export const extraBodyValueTypeLabels: Record<ExtraBodyValueType, string> = {
  string: "string",
  integer: "integer",
  number: "Number",
  boolean: "Boolean",
  object: "Object",
  array: "Array",
};

export type ExtraBodyArrayItemType = Exclude<ExtraBodyValueType, "array">;

export const extraBodyArrayItemTypes: readonly ExtraBodyArrayItemType[] = [
  "string",
  "integer",
  "number",
  "boolean",
  "object",
];

export const maxExtraBodyValueDepth = 4;
export const maxExtraBodyCollectionItems = 64;

export const extraBodyArraySelectionModeLabels: Record<ExtraBodyArraySelectionMode, string> = {
  fixed: "固定数组",
  single: "单选",
  multiple: "多选",
};

export type ExtraBodyArrayBehavior = "fixed" | "singleValue" | "singleArray" | "multiple";

export const extraBodyArrayBehaviorLabels: Record<ExtraBodyArrayBehavior, string> = {
  fixed: "固定数组",
  singleValue: "单选 · 输出单值",
  singleArray: "单选 · 输出数组",
  multiple: "多选 · 输出数组",
};

let fallbackExtraBodyId = 0;

function newExtraBodyId(prefix: "control" | "item"): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `${prefix}-${crypto.randomUUID()}`;
  }
  fallbackExtraBodyId += 1;
  return `${prefix}-${Date.now().toString(36)}-${fallbackExtraBodyId.toString(36)}`;
}

export type ExtraBodyObjectItemDraft = {
  key: string;
  value: ExtraBodyValueDraft;
};

export type ExtraBodyValueDraft = {
  valueType: ExtraBodyValueType;
  stringValue: string;
  integerText: string;
  numberText: string;
  booleanValue: boolean;
  objectItems: ExtraBodyObjectItemDraft[];
  arrayItemType: ExtraBodyArrayItemType;
  arrayItems: ExtraBodyValueDraft[];
  arraySelectionMode: ExtraBodyArraySelectionMode;
  singleSelectionOutput: ExtraBodySingleSelectionOutput;
  arrayControlId: string;
  itemId: string;
  itemLabel: string;
  itemDescription: string;
  itemDefaultSelected: boolean;
};

export type ExtraBodyParameterDraft = {
  key: string;
  description: string;
  value: ExtraBodyValueDraft;
};

export type ExtraBodyJsonPreview =
  | { json: string; error: null }
  | { json: null; error: string };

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
    icon: null,
    category: "text",
    isDefault: false,
    config: createDefaultModelConfig(),
  };
}

export type ContextWindowUnit = "k" | "m";

export function contextWindowInput(value: number | null): { amount: string; unit: ContextWindowUnit } {
  if (value === null) return { amount: "", unit: "k" };
  const unit: ContextWindowUnit = value >= 1_000_000 && value % 1_000_000 === 0 ? "m" : "k";
  const divisor = unit === "m" ? 1_000_000 : 1_000;
  return { amount: String(value / divisor), unit };
}

export function parseContextWindow(amount: string, unit: ContextWindowUnit): number | null {
  const parsed = optionalNumber(amount);
  if (parsed === null) return null;
  const value = parsed * (unit === "m" ? 1_000_000 : 1_000);
  if (!Number.isSafeInteger(value) || value <= 0 || value > 4_294_967_295) {
    throw new Error("上下文窗口换算后必须是有效的正整数");
  }
  return value;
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

export function categorySupportsModelTest(category: AiModelCategory): boolean {
  return category !== "image";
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
    value: newExtraBodyValueDraft(),
  };
}

export function newExtraBodyValueDraft(
  valueType: ExtraBodyValueType = "string",
): ExtraBodyValueDraft {
  return {
    valueType,
    stringValue: "",
    integerText: "",
    numberText: "",
    booleanValue: false,
    objectItems: [],
    arrayItemType: "string",
    arrayItems: [],
    arraySelectionMode: "fixed",
    singleSelectionOutput: "value",
    arrayControlId: "",
    itemId: "",
    itemLabel: "",
    itemDescription: "",
    itemDefaultSelected: false,
  };
}

export function newExtraBodyObjectItemDraft(): ExtraBodyObjectItemDraft {
  return { key: "", value: newExtraBodyValueDraft() };
}

export function newExtraBodyArrayItemDraft(
  itemType: ExtraBodyArrayItemType,
): ExtraBodyValueDraft {
  return { ...newExtraBodyValueDraft(itemType), itemId: newExtraBodyId("item") };
}

export function extraBodyParameterToDraft(
  parameter: ExtraBodyParameter,
): ExtraBodyParameterDraft {
  return {
    key: parameter.key,
    description: parameter.description,
    value: extraBodyValueToDraft(parameter.value, parameter.key === "tools"),
  };
}

export function extraBodyValueToDraft(
  value: ExtraBodyValue,
  legacyRootTools = false,
): ExtraBodyValueDraft {
  const arrayItemType = value.arrayItemType && value.arrayItemType !== "array"
    ? value.arrayItemType
    : "string";
  return {
    valueType: value.valueType,
    stringValue: value.stringValue ?? "",
    integerText: value.integerValue === null || value.integerValue === undefined
      ? ""
      : String(value.integerValue),
    numberText: value.numberValue === null || value.numberValue === undefined
      ? ""
      : String(value.numberValue),
    booleanValue: value.booleanValue ?? false,
    objectItems: (value.objectItems ?? []).map((item) => ({
      key: item.key,
      value: extraBodyValueToDraft(item.value),
    })),
    arrayItemType,
    arrayItems: (value.arrayItems ?? []).map((item) => extraBodyValueToDraft(item)),
    arraySelectionMode: value.arraySelectionMode ?? "fixed",
    singleSelectionOutput: value.singleSelectionOutput
      ?? (legacyRootTools && value.arraySelectionMode === "single" ? "array" : "value"),
    arrayControlId: value.arrayControlId ?? "",
    itemId: value.itemId ?? "",
    itemLabel: value.itemLabel ?? "",
    itemDescription: value.itemDescription ?? "",
    itemDefaultSelected: value.itemDefaultSelected ?? false,
  };
}

export function changeExtraBodyValueType(
  draft: ExtraBodyValueDraft,
  valueType: ExtraBodyValueType,
): ExtraBodyValueDraft {
  if (draft.valueType === valueType) return draft;
  return newExtraBodyValueDraft(valueType);
}

export function changeExtraBodyArrayItemType(
  draft: ExtraBodyValueDraft,
  itemType: ExtraBodyArrayItemType,
): ExtraBodyValueDraft {
  if (draft.arrayItemType === itemType) return draft;
  return { ...draft, arrayItemType: itemType, arrayItems: [] };
}

export function changeExtraBodyArraySelectionMode(
  draft: ExtraBodyValueDraft,
  mode: ExtraBodyArraySelectionMode,
): ExtraBodyValueDraft {
  if (draft.valueType !== "array" || draft.arraySelectionMode === mode) return draft;
  const wasFixed = draft.arraySelectionMode === "fixed";
  let selectedSingle = draft.arrayItems.findIndex((item) => item.itemDefaultSelected);
  if (selectedSingle < 0 && draft.arrayItems.length > 0) selectedSingle = 0;
  return {
    ...draft,
    arraySelectionMode: mode,
    singleSelectionOutput: mode === "single" ? draft.singleSelectionOutput : "value",
    arrayControlId: mode === "fixed"
      ? draft.arrayControlId
      : draft.arrayControlId || newExtraBodyId("control"),
    arrayItems: draft.arrayItems.map((item, index) => ({
      ...item,
      itemId: item.itemId || newExtraBodyId("item"),
      itemDefaultSelected: mode === "fixed"
        ? item.itemDefaultSelected
        : mode === "single"
          ? index === selectedSingle
          : wasFixed
            ? true
            : item.itemDefaultSelected,
    })),
  };
}

export function extraBodyArrayBehavior(draft: ExtraBodyValueDraft): ExtraBodyArrayBehavior {
  if (draft.arraySelectionMode === "single") {
    return draft.singleSelectionOutput === "array" ? "singleArray" : "singleValue";
  }
  return draft.arraySelectionMode;
}

export function changeExtraBodyArrayBehavior(
  draft: ExtraBodyValueDraft,
  behavior: ExtraBodyArrayBehavior,
): ExtraBodyValueDraft {
  if (behavior === "singleValue" || behavior === "singleArray") {
    return {
      ...changeExtraBodyArraySelectionMode(draft, "single"),
      singleSelectionOutput: behavior === "singleArray" ? "array" : "value",
    };
  }
  return changeExtraBodyArraySelectionMode(draft, behavior);
}

export function extraBodyDraftToParameter(
  draft: ExtraBodyParameterDraft,
): ExtraBodyParameter {
  const key = draft.key.trim();
  if (!key) throw new Error("每个 extra_body 参数都需要填写键");
  const description = draft.description.trim();
  validateSelectableArrayDescriptions(draft.value, description, `参数 ${key}`);
  return {
    key,
    description,
    value: extraBodyDraftToValue(draft.value, `参数 ${key}`, 1),
  };
}

export function extraBodyDraftsToParameters(
  drafts: readonly ExtraBodyParameterDraft[],
): ExtraBodyParameter[] {
  const parameters = drafts.map(extraBodyDraftToParameter);
  const keys = new Set<string>();
  for (const parameter of parameters) {
    if (keys.has(parameter.key)) {
      throw new Error(`extra_body 参数键不能重复：${parameter.key}`);
    }
    keys.add(parameter.key);
  }
  return parameters;
}

export function createExtraBodyJsonPreview(
  drafts: readonly ExtraBodyParameterDraft[],
): ExtraBodyJsonPreview {
  try {
    const parameters = extraBodyDraftsToParameters(drafts);
    const body = Object.create(null) as { [key: string]: JsonValue };
    for (const parameter of parameters) {
      body[parameter.key] = extraBodyValueToJson(parameter.value, `参数 ${parameter.key}`);
    }
    return { json: JSON.stringify(body, null, 2), error: null };
  } catch (error) {
    return {
      json: null,
      error: error instanceof Error ? error.message : "无法生成 extra_body JSON 预览",
    };
  }
}

function extraBodyValueToJson(value: ExtraBodyValue, label: string): JsonValue {
  switch (value.valueType) {
    case "string":
      return requiredExtraBodyValue(value.stringValue, label);
    case "integer":
      return requiredExtraBodyValue(value.integerValue, label);
    case "number":
      return requiredExtraBodyValue(value.numberValue, label);
    case "boolean":
      return requiredExtraBodyValue(value.booleanValue, label);
    case "object": {
      const result = Object.create(null) as { [key: string]: JsonValue };
      for (const item of value.objectItems ?? []) {
        result[item.key] = extraBodyValueToJson(item.value, `${label}.${item.key}`);
      }
      return result;
    }
    case "array": {
      const items = value.arraySelectionMode === undefined || value.arraySelectionMode === "fixed"
        ? value.arrayItems ?? []
        : (value.arrayItems ?? []).filter((item) => item.itemDefaultSelected);
      if (value.arraySelectionMode === "single" && value.singleSelectionOutput !== "array") {
        const selected = items[0];
        if (!selected) throw new Error(`${label} 的单选 Array 缺少默认选项`);
        return extraBodyValueToJson(selected, `${label}[0]`);
      }
      return items.map((item, index) => (
        extraBodyValueToJson(item, `${label}[${index}]`)
      ));
    }
  }
}

function requiredExtraBodyValue<T extends string | number | boolean>(
  value: T | null | undefined,
  label: string,
): T {
  if (value === null || value === undefined) {
    throw new Error(`${label} 缺少对应类型的值`);
  }
  return value;
}

export function extraBodyDraftToValue(
  draft: ExtraBodyValueDraft,
  label: string,
  depth: number,
): ExtraBodyValue {
  if (depth > maxExtraBodyValueDepth) {
    throw new Error(`${label} 最多允许递归嵌套 ${maxExtraBodyValueDepth} 层`);
  }
  const metadata = extraBodyDraftMetadata(draft);
  switch (draft.valueType) {
    case "string":
      return { valueType: "string", stringValue: draft.stringValue, ...metadata };
    case "integer": {
      if (!draft.integerText.trim()) throw new Error(`${label} 需要设置 integer 值`);
      const value = Number(draft.integerText);
      if (!Number.isSafeInteger(value)) throw new Error(`${label} 必须是安全整数`);
      return { valueType: "integer", integerValue: value, ...metadata };
    }
    case "number": {
      if (!draft.numberText.trim()) throw new Error(`${label} 需要设置 Number 值`);
      const value = Number(draft.numberText);
      if (!Number.isFinite(value)) throw new Error(`${label} 必须是有限数字`);
      return { valueType: "number", numberValue: value, ...metadata };
    }
    case "boolean":
      return { valueType: "boolean", booleanValue: draft.booleanValue, ...metadata };
    case "object": {
      if (draft.objectItems.length > maxExtraBodyCollectionItems) {
        throw new Error(`${label} 的 Object 子项不能超过 ${maxExtraBodyCollectionItems} 个`);
      }
      const keys = new Set<string>();
      return {
        valueType: "object",
        objectItems: draft.objectItems.map((item, index) => {
          const key = item.key.trim();
          if (!key) throw new Error(`${label} 的第 ${index + 1} 个 Object 子项需要填写键`);
          if (keys.has(key)) throw new Error(`${label} 的 Object 子项键不能重复：${key}`);
          keys.add(key);
          return {
            key,
            value: extraBodyDraftToValue(item.value, `${label}.${key}`, depth + 1),
          };
        }),
        ...metadata,
      };
    }
    case "array": {
      if (draft.arrayItems.length > maxExtraBodyCollectionItems) {
        throw new Error(`${label} 的 Array 元素不能超过 ${maxExtraBodyCollectionItems} 个`);
      }
      const dynamic = draft.arraySelectionMode !== "fixed";
      if (dynamic && !draft.arrayControlId.trim()) {
        throw new Error(`${label} 需要设置可选择数组控件 ID`);
      }
      const itemIds = new Set<string>();
      let defaultCount = 0;
      const arrayItems = draft.arrayItems.map((item, index) => {
        if (item.valueType !== draft.arrayItemType) {
          throw new Error(`${label} 的第 ${index + 1} 个 Array 元素类型不一致`);
        }
        if (dynamic) {
          const itemId = item.itemId.trim();
          if (!itemId || itemIds.has(itemId)) {
            throw new Error(`${label} 的 Array 选项 ID 不能为空或重复`);
          }
          itemIds.add(itemId);
          if (!item.itemDescription.trim()) {
            throw new Error(`${label} 的第 ${index + 1} 个 Array 选项需要填写元素描述`);
          }
          if (item.itemDefaultSelected) defaultCount += 1;
        }
        return extraBodyDraftToValue(item, `${label}[${index}]`, depth + 1);
      });
      if (draft.arraySelectionMode === "single" && defaultCount !== 1) {
        throw new Error(`${label} 的单选 Array 必须且只能设置一个默认选项`);
      }
      return {
        valueType: "array",
        arrayItemType: draft.arrayItemType,
        arrayItems,
        arraySelectionMode: draft.arraySelectionMode,
        ...(draft.arraySelectionMode === "single"
          ? { singleSelectionOutput: draft.singleSelectionOutput }
          : {}),
        ...(draft.arrayControlId.trim() ? { arrayControlId: draft.arrayControlId.trim() } : {}),
        ...metadata,
      };
    }
  }
}

function validateSelectableArrayDescriptions(
  draft: ExtraBodyValueDraft,
  displayDescription: string,
  label: string,
): void {
  if (draft.valueType === "array" && draft.arraySelectionMode !== "fixed" && !displayDescription) {
    throw new Error(`${label} 需要填写前台显示描述`);
  }
  if (draft.valueType === "object") {
    for (const item of draft.objectItems) {
      validateSelectableArrayDescriptions(
        item.value,
        item.value.itemDescription.trim(),
        `${label}.${item.key.trim() || "未命名子项"}`,
      );
    }
  } else if (draft.valueType === "array") {
    draft.arrayItems.forEach((item, index) => {
      validateSelectableArrayDescriptions(
        item,
        item.itemDescription.trim(),
        `${label}[${index}]`,
      );
    });
  }
}

function extraBodyDraftMetadata(draft: ExtraBodyValueDraft): Partial<ExtraBodyValue> {
  return {
    ...(draft.itemId.trim() ? { itemId: draft.itemId.trim() } : {}),
    ...(draft.itemLabel.trim() ? { itemLabel: draft.itemLabel.trim() } : {}),
    ...(draft.itemDescription.trim() ? { itemDescription: draft.itemDescription.trim() } : {}),
    ...(draft.itemDefaultSelected ? { itemDefaultSelected: true } : {}),
  };
}
