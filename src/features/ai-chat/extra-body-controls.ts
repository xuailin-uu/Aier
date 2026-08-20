import type {
  ExtraBodyArraySelectionMode,
  ExtraBodyParameter,
  ExtraBodySelection,
  ExtraBodyValue,
} from "../../lib/ipc/bindings";

export type ExtraBodySelectionState = Record<string, string[]>;

export type ExtraBodyControlOption = {
  id: string;
  label: string;
};

export type ExtraBodyControl = {
  controlId: string;
  label: string;
  mode: Exclude<ExtraBodyArraySelectionMode, "fixed">;
  options: ExtraBodyControlOption[];
  defaultSelectedItemIds: string[];
};

export function activeExtraBodyControls(
  parameters: readonly ExtraBodyParameter[],
  selections: ExtraBodySelectionState,
): ExtraBodyControl[] {
  const controls: ExtraBodyControl[] = [];
  for (const parameter of parameters) {
    collectControls(
      parameter.value,
      parameter.description.trim() || "未填写参数描述",
      selections,
      controls,
    );
  }
  return controls;
}

export function effectiveExtraBodySelectedItemIds(
  control: ExtraBodyControl,
  requested: readonly string[] | undefined,
): string[] {
  const allowed = new Set(control.options.map((option) => option.id));
  const unique = (requested ?? control.defaultSelectedItemIds).filter(
    (itemId, index, values) => allowed.has(itemId) && values.indexOf(itemId) === index,
  );
  if (control.mode === "multiple") return unique;
  if (unique[0]) return [unique[0]];
  const fallback = control.defaultSelectedItemIds.find((itemId) => allowed.has(itemId))
    ?? control.options[0]?.id;
  return fallback ? [fallback] : [];
}

export function buildExtraBodySelections(
  controls: readonly ExtraBodyControl[],
  selections: ExtraBodySelectionState,
): ExtraBodySelection[] {
  return controls.map((control) => ({
    controlId: control.controlId,
    selectedItemIds: effectiveExtraBodySelectedItemIds(control, selections[control.controlId]),
  }));
}

export function extraBodyControlSummary(
  control: ExtraBodyControl,
  selectedItemIds: readonly string[],
): string {
  const labels = selectedItemIds.flatMap((itemId) => {
    const option = control.options.find((candidate) => candidate.id === itemId);
    return option ? [option.label] : [];
  });
  if (labels.length === 0) return "未选择";
  if (labels.length <= 2) return labels.join("、");
  return `已选 ${labels.length} 项`;
}

function collectControls(
  value: ExtraBodyValue,
  displayLabel: string,
  selections: ExtraBodySelectionState,
  output: ExtraBodyControl[],
): void {
  if (value.valueType === "object") {
    for (const item of value.objectItems ?? []) {
      collectControls(
        item.value,
        item.value.itemDescription?.trim() || displayLabel,
        selections,
        output,
      );
    }
    return;
  }
  if (value.valueType !== "array") return;

  const items = value.arrayItems ?? [];
  const mode = value.arraySelectionMode ?? "fixed";
  if (mode === "fixed") {
    items.forEach((item) => {
      collectControls(
        item,
        item.itemDescription?.trim() || displayLabel,
        selections,
        output,
      );
    });
    return;
  }

  const controlId = value.arrayControlId?.trim();
  if (!controlId) return;
  const options = items.flatMap((item) => {
    const id = item.itemId?.trim();
    if (!id) return [];
    return [{
      id,
      label: item.itemDescription?.trim() || "未填写元素描述",
    }];
  });
  const control: ExtraBodyControl = {
    controlId,
    label: displayLabel,
    mode,
    options,
    defaultSelectedItemIds: items.flatMap((item) => (
      item.itemDefaultSelected && item.itemId ? [item.itemId] : []
    )),
  };
  output.push(control);
  const selected = new Set(
    effectiveExtraBodySelectedItemIds(control, selections[controlId]),
  );
  for (const item of items) {
    if (item.itemId && selected.has(item.itemId)) {
      collectControls(
        item,
        item.itemDescription?.trim() || displayLabel,
        selections,
        output,
      );
    }
  }
}
