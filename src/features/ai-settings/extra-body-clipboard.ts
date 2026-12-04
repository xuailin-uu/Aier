import type { ExtraBodyParameter, ExtraBodyValue } from "../../lib/ipc/bindings";
import {
  extraBodyDraftsToParameters,
  extraBodyParameterToDraft,
  extraBodyArrayItemTypes,
  maxExtraBodyCollectionItems,
  maxExtraBodyParameters,
  maxExtraBodyValueDepth,
  type ExtraBodyParameterDraft,
} from "./model-config";

const clipboardFormat = "tools-desktop.extra-body";
const clipboardVersion = 1;
const maxClipboardBytes = 64 * 1024;
const invalidConfiguration = "剪贴板内容不是有效的 extra_body 参数配置。";

function checkClipboardSize(text: string) {
  if (text.length > maxClipboardBytes || new TextEncoder().encode(text).length > maxClipboardBytes) {
    throw new Error("extra_body 参数配置超过剪贴板大小上限。");
  }
}

export function encodeExtraBodyClipboard(drafts: readonly ExtraBodyParameterDraft[]): string {
  const text = JSON.stringify({
    format: clipboardFormat,
    version: clipboardVersion,
    parameters: extraBodyDraftsToParameters(drafts),
  });
  checkClipboardSize(text);
  return text;
}

export function decodeExtraBodyClipboard(text: string): ExtraBodyParameterDraft[] {
  checkClipboardSize(text);
  let payload: unknown;
  try {
    payload = JSON.parse(text);
  } catch {
    throw new Error(invalidConfiguration);
  }
  if (!isRecord(payload) || payload.format !== clipboardFormat || payload.version !== clipboardVersion
    || !Array.isArray(payload.parameters) || payload.parameters.length > maxExtraBodyParameters
    || !payload.parameters.every(isParameter)) {
    throw new Error(invalidConfiguration);
  }
  const drafts = payload.parameters.map(extraBodyParameterToDraft);
  extraBodyDraftsToParameters(drafts);
  return drafts;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isParameter(value: unknown): value is ExtraBodyParameter {
  return isRecord(value) && typeof value.key === "string" && typeof value.description === "string"
    && isValue(value.value, 1);
}

function isValue(value: unknown, depth: number): value is ExtraBodyValue {
  if (!isRecord(value) || depth > maxExtraBodyValueDepth) return false;
  const { valueType, itemId, itemLabel, itemDescription, itemDefaultSelected, objectItems, arrayItems } = value;
  if ([itemId, itemLabel, itemDescription].some((field) => field !== undefined && typeof field !== "string")
    || (itemDefaultSelected !== undefined && typeof itemDefaultSelected !== "boolean")
    || (value.stringValue !== undefined && valueType !== "string")
    || (value.integerValue !== undefined && valueType !== "integer")
    || (value.numberValue !== undefined && valueType !== "number")
    || (value.booleanValue !== undefined && valueType !== "boolean")
    || (valueType !== "array" && [value.arrayItemType, value.arraySelectionMode, value.singleSelectionOutput,
      value.arrayControlId].some((field) => field !== undefined))
    || (objectItems !== undefined && valueType !== "object")
    || (arrayItems !== undefined && valueType !== "array")) return false;

  switch (valueType) {
    case "string": return typeof value.stringValue === "string";
    case "integer": return Number.isSafeInteger(value.integerValue);
    case "number": return Number.isFinite(value.numberValue);
    case "boolean": return typeof value.booleanValue === "boolean";
    case "object":
      return Array.isArray(objectItems) && objectItems.length <= maxExtraBodyCollectionItems
        && objectItems.every((item: unknown) => (
          isRecord(item) && typeof item.key === "string" && isValue(item.value, depth + 1)
        ));
    case "array": {
      const { arrayItemType, arraySelectionMode, singleSelectionOutput, arrayControlId } = value;
      return extraBodyArrayItemTypes.some((type) => arrayItemType === type)
        && (arraySelectionMode === "fixed" || arraySelectionMode === "single" || arraySelectionMode === "multiple")
        && (singleSelectionOutput === undefined || singleSelectionOutput === "value" || singleSelectionOutput === "array")
        && (arrayControlId === undefined || typeof arrayControlId === "string")
        && Array.isArray(arrayItems) && arrayItems.length <= maxExtraBodyCollectionItems
        && arrayItems.every((item: unknown) => isValue(item, depth + 1) && item.valueType === arrayItemType);
    }
    default: return false;
  }
}
