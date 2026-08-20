import { useState, type CSSProperties, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  closestCenter,
  DndContext,
  PointerSensor,
  useSensor,
  useSensors,
  type CollisionDetection,
  type DragEndEvent,
  type Modifier,
} from "@dnd-kit/core";
import {
  SortableContext,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  Cpu,
  GripVertical,
  LoaderCircle,
  Pencil,
  Plus,
  Search,
  Star,
  Trash2,
  X,
} from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";

import {
  commands,
  type AiModel,
  type AiModelCategory,
  type AiModelConfig,
  type AiProvider,
  type ExtraBodyValueType,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import {
  changeExtraBodyParameterType,
  categoryLabels,
  categoryPurpose,
  createDefaultModelConfig,
  extraBodyDraftToParameter,
  extraBodyParameterToDraft,
  extraBodyValueTypeLabels,
  extraBodyValueTypes,
  newExtraBodyParameterDraft,
  modelOrderAfterDrop,
  optionalNumber,
  parseDimensions,
  purposeLabels,
  type ExtraBodyParameterDraft,
} from "./model-config";
import {
  aiModelQueryKey,
  aiProviderQueryKey,
  invalidateAiModelsAndProviders,
} from "./queries";
const categories: readonly AiModelCategory[] = ["text", "multimodal", "image", "embedding", "reranker"];

type EditorState =
  | { kind: "new"; providerId: string; modelId: string }
  | { kind: "edit"; model: AiModel };

export function AiModelsPage() {
  const queryClient = useQueryClient();
  const modelsQuery = useQuery({
    queryKey: aiModelQueryKey,
    queryFn: () => commandData(commands.listAiModels()),
  });
  const providersQuery = useQuery({
    queryKey: aiProviderQueryKey,
    queryFn: () => commandData(commands.listAiProviders()),
  });
  const [providerFilter, setProviderFilter] = useState("all");
  const [categoryFilter, setCategoryFilter] = useState<AiModelCategory | "all">("all");
  const [search, setSearch] = useState("");
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [deleteModel, setDeleteModel] = useState<AiModel | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 6 } }));

  const models = modelsQuery.data ?? [];
  const providers = providersQuery.data ?? [];
  const filteredModels = models.filter((model) => {
    const term = search.trim().toLocaleLowerCase();
    return (
      (providerFilter === "all" || model.providerId === providerFilter) &&
      (categoryFilter === "all" || model.category === categoryFilter) &&
      (!term ||
        model.modelId.toLocaleLowerCase().includes(term) ||
        model.displayName.toLocaleLowerCase().includes(term) ||
        model.providerName.toLocaleLowerCase().includes(term))
    );
  });

  const invalidateModels = async () => {
    await invalidateAiModelsAndProviders(queryClient);
  };

  const runAction = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setNotice(null);
    try {
      await action();
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  const saveModel = async (value: {
    providerId: string;
    modelId: string;
    displayName: string;
    category: AiModelCategory;
    isDefault: boolean;
    config: AiModelConfig;
  }) => {
    if (!editor) return;
    if (editor.kind === "new") {
      await commandData(commands.createAiModel(value));
    } else {
      await commandData(commands.updateAiModel({ id: editor.model.id, ...value }));
    }
    setEditor(null);
    await invalidateModels();
  };

  const handleSortEnd = ({ active, over }: DragEndEvent) => {
    if (!over || active.id === over.id) return;
    const draggedModel = models.find((model) => model.id === String(active.id));
    const targetModel = models.find((model) => model.id === String(over.id));
    if (!draggedModel || !targetModel || draggedModel.purpose !== targetModel.purpose) return;
    const position = draggedModel.sortOrder < targetModel.sortOrder ? "after" : "before";
    const nextOrder = modelOrderAfterDrop(models, draggedModel.id, targetModel.id, position);
    if (!nextOrder) return;
    void runAction(async () => {
      await commandData(commands.reorderAiModels(nextOrder));
      await queryClient.invalidateQueries({ queryKey: aiModelQueryKey });
    });
  };

  const makeDefault = (model: AiModel) =>
    runAction(async () => {
      await commandData(
        commands.updateAiModel({
          id: model.id,
          providerId: model.providerId,
          modelId: model.modelId,
          displayName: model.displayName,
          category: model.category,
          isDefault: true,
          config: model.config,
        }),
      );
      await queryClient.invalidateQueries({ queryKey: aiModelQueryKey });
    });

  const confirmDelete = async () => {
    if (!deleteModel) return;
    await runAction(async () => {
      await commandData(commands.deleteAiModel({ modelId: deleteModel.id }));
      setDeleteModel(null);
      await invalidateModels();
    });
  };

  return (
    <section className="ai-settings" aria-labelledby="models-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="models-heading">模型池</h2>
          <p>配置前台可选模型、场景默认项、能力及厂商扩展参数。</p>
        </div>
        <button className="button button--primary" type="button" disabled={providers.length === 0} title={providers.length ? undefined : "请先添加模型供应商"} onClick={() => setEditor({ kind: "new", providerId: providers[0]?.id ?? "", modelId: "" })}>
          <Plus size={15} aria-hidden="true" />新增模型
        </button>
      </header>

      {notice && (
        <div className="settings-notice settings-notice--error" role="alert">
          <span>{notice}</span>
          <button className="icon-button" type="button" aria-label="关闭提示" onClick={() => setNotice(null)}><X size={14} /></button>
        </div>
      )}

      <div className="settings-filters">
        <label className="search-field">
          <Search size={15} aria-hidden="true" />
          <input aria-label="搜索模型" placeholder="搜索模型 ID、名称或供应商" value={search} onChange={(event) => setSearch(event.target.value)} />
        </label>
        <label><span className="sr-only">供应商筛选</span>
          <select value={providerFilter} onChange={(event) => setProviderFilter(event.target.value)}>
            <option value="all">全部供应商</option>
            {providers.map((provider) => <option key={provider.id} value={provider.id}>{provider.name}</option>)}
          </select>
        </label>
        <label><span className="sr-only">模型分类筛选</span>
          <select value={categoryFilter} onChange={(event) => setCategoryFilter(event.target.value as AiModelCategory | "all")}>
            <option value="all">全部分类</option>
            {categories.map((category) => <option key={category} value={category}>{categoryLabels[category]}</option>)}
          </select>
        </label>
      </div>

      {modelsQuery.isLoading || providersQuery.isLoading ? (
        <div className="settings-state"><LoaderCircle className="is-spinning" size={18} />正在读取模型池…</div>
      ) : modelsQuery.isError || providersQuery.isError ? (
        <div className="settings-state settings-state--error">{errorMessage(modelsQuery.error ?? providersQuery.error)}</div>
      ) : models.length === 0 ? (
        <div className="settings-empty">
          <Cpu size={28} aria-hidden="true" />
          <h3>模型池为空</h3>
          <p>{providers.length ? "从供应商获取模型，或手动添加真实模型 ID。" : "请先在模型供应商页面完成配置。"}</p>
        </div>
      ) : filteredModels.length === 0 ? (
        <div className="settings-state">没有符合当前筛选条件的模型。</div>
      ) : (
        <DndContext sensors={sensors} modifiers={verticalDragModifiers} collisionDetection={samePurposeCollisionDetection} onDragEnd={handleSortEnd}>
          <div className="settings-table-wrap">
            <table className="settings-table settings-table--models">
              <thead><tr><th className="model-sort-column">序号</th><th>模型</th><th>分类 / 场景</th><th>供应商</th><th>更新时间</th><th><span className="sr-only">操作</span></th></tr></thead>
              <SortableContext items={filteredModels.map((model) => model.id)} strategy={verticalListSortingStrategy}>
                <tbody>
                  {filteredModels.map((model) => <SortableModelRow key={model.id} model={model} disabled={busy} onMakeDefault={() => void makeDefault(model)} onEdit={() => setEditor({ kind: "edit", model })} onDelete={() => setDeleteModel(model)} />)}
                </tbody>
              </SortableContext>
            </table>
          </div>
        </DndContext>
      )}

      {editor && (
        <ModelDialog
          key={editor.kind === "edit" ? editor.model.id : `${editor.providerId}:${editor.modelId}`}
          editor={editor}
          providers={providers}
          onClose={() => {
            setEditor(null);
          }}
          onSave={saveModel}
        />
      )}

      <AlertDialog.Root open={deleteModel !== null} onOpenChange={(open) => !open && setDeleteModel(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
          <AlertDialog.Content className="dialog-content dialog-content--small">
            <AlertDialog.Title>删除模型配置</AlertDialog.Title>
            <AlertDialog.Description>将从模型池删除“{deleteModel?.displayName}”，不会删除供应商或远端模型。</AlertDialog.Description>
            <div className="dialog-actions">
              <AlertDialog.Cancel className="button button--secondary">取消</AlertDialog.Cancel>
              <AlertDialog.Action className="button button--destructive" onClick={() => void confirmDelete()}>确认删除</AlertDialog.Action>
            </div>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}

const samePurposeCollisionDetection: CollisionDetection = (args) => {
  const purpose = args.active.data.current?.purpose;
  return closestCenter({
    ...args,
    droppableContainers: args.droppableContainers.filter(
      (container) => container.data.current?.purpose === purpose,
    ),
  });
};

const restrictToVerticalAxis: Modifier = ({ transform }) => ({ ...transform, x: 0 });
const verticalDragModifiers = [restrictToVerticalAxis];

function SortableModelRow({ model, disabled, onMakeDefault, onEdit, onDelete }: { model: AiModel; disabled: boolean; onMakeDefault: () => void; onEdit: () => void; onDelete: () => void }) {
  const {
    attributes,
    listeners,
    setActivatorNodeRef,
    setNodeRef,
    transform,
    transition,
    isDragging,
  } = useSortable({
    id: model.id,
    disabled,
    data: { purpose: model.purpose },
  });
  const style: CSSProperties = {
    position: "relative",
    zIndex: isDragging ? 2 : undefined,
    transform: CSS.Transform.toString(transform),
    transition,
  };
  return (
    <tr ref={setNodeRef} style={style} className={isDragging ? "model-row--dragging" : undefined}>
      <td className="model-sort-column">
        <button
          ref={setActivatorNodeRef}
          className="model-sort-handle"
          type="button"
          disabled={disabled}
          aria-label={`拖拽调整 ${model.displayName} 排序，当前第 ${model.sortOrder + 1} 位`}
          title="按住并拖动整行排序"
          {...attributes}
          {...listeners}
        >
          <GripVertical size={15} aria-hidden="true" />
          <span>{model.sortOrder + 1}</span>
        </button>
      </td>
      <td className="model-name-cell"><strong>{model.displayName}</strong><small title={model.modelId}>{model.modelId}</small></td>
      <td>
        <div className="model-badges">
          <span className="status-chip">{categoryLabels[model.category]}</span>
          {model.isDefault && <span className="status-chip status-chip--primary"><Star size={11} />{purposeLabels[model.purpose]}默认</span>}
        </div>
      </td>
      <td>{model.providerName}</td>
      <td><time className="settings-table__timestamp" dateTime={model.updatedAt} title={model.updatedAt}>{formatUpdatedAt(model.updatedAt)}</time></td>
      <td>
        <div className="row-actions">
          <button className="button button--quiet" type="button" disabled={disabled || model.isDefault} onClick={onMakeDefault}><Star size={14} />设为默认</button>
          <button className="icon-button" type="button" aria-label={`编辑 ${model.displayName}`} disabled={disabled} onClick={onEdit}><Pencil size={14} /></button>
          <button className="icon-button icon-button--destructive" type="button" aria-label={`删除 ${model.displayName}`} disabled={disabled} onClick={onDelete}><Trash2 size={14} /></button>
        </div>
      </td>
    </tr>
  );
}

function ModelDialog({ editor, providers, onClose, onSave }: { editor: EditorState; providers: AiProvider[]; onClose: () => void; onSave: (value: { providerId: string; modelId: string; displayName: string; category: AiModelCategory; isDefault: boolean; config: AiModelConfig }) => Promise<void> }) {
  const existing = editor.kind === "edit" ? editor.model : null;
  const initialConfig = existing?.config ?? createDefaultModelConfig();
  const initialProviderId = editor.kind === "edit" ? editor.model.providerId : editor.providerId;
  const initialModelId = editor.kind === "edit" ? editor.model.modelId : editor.modelId;
  const [providerId, setProviderId] = useState(initialProviderId || providers[0]?.id || "");
  const [modelId, setModelId] = useState(initialModelId);
  const [displayName, setDisplayName] = useState(existing?.displayName ?? initialModelId);
  const [category, setCategory] = useState<AiModelCategory>(existing?.category ?? "text");
  const [isDefault, setIsDefault] = useState(existing?.isDefault ?? false);
  const [supportsVision, setSupportsVision] = useState(initialConfig.capabilities.supportsVision);
  const [supportsStructuredOutput, setSupportsStructuredOutput] = useState(initialConfig.capabilities.supportsStructuredOutput);
  const [supportsFunctionCalling, setSupportsFunctionCalling] = useState(initialConfig.capabilities.supportsFunctionCalling);
  const [contextWindow, setContextWindow] = useState(initialConfig.contextWindow?.toString() ?? "");
  const [maxTokens, setMaxTokens] = useState(initialConfig.generation.maxTokens?.toString() ?? "");
  const [temperature, setTemperature] = useState(initialConfig.generation.temperature?.toString() ?? "");
  const [topP, setTopP] = useState(initialConfig.generation.topP?.toString() ?? "");
  const [frequencyPenalty, setFrequencyPenalty] = useState(initialConfig.generation.frequencyPenalty?.toString() ?? "");
  const [presencePenalty, setPresencePenalty] = useState(initialConfig.generation.presencePenalty?.toString() ?? "");
  const [dimensions, setDimensions] = useState(initialConfig.embeddingDimensions.join(", "));
  const [extraBodyParameters, setExtraBodyParameters] = useState<ExtraBodyParameterDraft[]>(
    (initialConfig.extraBodyParameters ?? []).map(extraBodyParameterToDraft),
  );
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const isTextLike = category === "text" || category === "multimodal";

  const selectedProvider = providers.find((provider) => provider.id === providerId);
  const selectedProtocol = selectedProvider?.apiFormat;

  const updateExtraBodyParameter = (index: number, value: ExtraBodyParameterDraft) => {
    setExtraBodyParameters((current) => current.map((parameter, parameterIndex) => parameterIndex === index ? value : parameter));
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError(null);
    try {
      if (!providerId || !modelId.trim() || !displayName.trim()) throw new Error("请填写供应商、模型 ID 和显示名称");
      const baseConfig = createDefaultModelConfig();
      const parameters = isTextLike ? extraBodyParameters.map(extraBodyDraftToParameter) : [];
      if (new Set(parameters.map((parameter) => parameter.key)).size !== parameters.length) {
        throw new Error("extra_body 参数键不能重复");
      }
      const parsedContextWindow = isTextLike ? integerOrNull(contextWindow, "上下文窗口") : null;
      const parsedMaxTokens = isTextLike ? integerOrNull(maxTokens, "最大输出 Token") : null;
      if (parsedContextWindow !== null && parsedMaxTokens !== null && parsedMaxTokens > parsedContextWindow) {
        throw new Error("最大输出 Token 不能超过上下文窗口");
      }
      const config: AiModelConfig = isTextLike ? {
        ...baseConfig,
        capabilities: { supportsVision: category === "multimodal" && supportsVision, supportsStructuredOutput, supportsFunctionCalling },
        contextWindow: parsedContextWindow,
        generation: {
          maxTokens: parsedMaxTokens,
          temperature: rangedNumberOrNull(temperature, "温度", 0, 2),
          topP: rangedNumberOrNull(topP, "top_p", 0, 1),
          frequencyPenalty: rangedNumberOrNull(frequencyPenalty, "频率惩罚", -2, 2),
          presencePenalty: rangedNumberOrNull(presencePenalty, "存在惩罚", -2, 2),
        },
        extraBodyParameters: parameters,
      } : {
        ...baseConfig,
        embeddingDimensions: category === "embedding" ? parseDimensions(dimensions) : [],
      };
      setSubmitting(true);
      await onSave({ providerId, modelId: modelId.trim(), displayName: displayName.trim(), category, isDefault, config });
    } catch (submitError) {
      setError(errorMessage(submitError));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content model-dialog">
          <form noValidate onSubmit={(event) => void submit(event)}>
            <div className="dialog-heading">
              <div><Dialog.Title>{existing ? "编辑模型" : "新增模型"}</Dialog.Title><Dialog.Description>模型 ID 用于真实请求，显示名称用于前台切换。</Dialog.Description></div>
              <Dialog.Close className="icon-button" aria-label="关闭"><X size={16} /></Dialog.Close>
            </div>
            <section className="model-form-section">
              <h3>基础信息</h3>
              <div className="settings-form-grid">
                <label className="field-label">供应商<select value={providerId} onChange={(event) => setProviderId(event.target.value)}>{providers.map((provider) => <option key={provider.id} value={provider.id}>{provider.name}</option>)}</select></label>
                <label className="field-label">模型分类<select value={category} onChange={(event) => setCategory(event.target.value as AiModelCategory)}>{categories.map((entry) => <option key={entry} value={entry}>{categoryLabels[entry]}</option>)}</select></label>
                <label className="field-label">真实模型 ID<input maxLength={256} value={modelId} onChange={(event) => { setModelId(event.target.value); if (!displayName) setDisplayName(event.target.value); }} /></label>
                <label className="field-label">显示名称<input maxLength={120} value={displayName} onChange={(event) => setDisplayName(event.target.value)} /></label>
                <label className="checkbox-field settings-form-grid__wide"><input type="checkbox" checked={isDefault} onChange={(event) => setIsDefault(event.target.checked)} /><span>设为“{purposeLabels[categoryPurpose(category)]}”场景默认模型</span></label>
              </div>
            </section>

            {category === "embedding" && <section className="model-form-section"><h3>向量配置</h3><label className="field-label">支持的维度列表<input placeholder="例如：768, 1024, 1536" value={dimensions} onChange={(event) => setDimensions(event.target.value)} /><small>正整数，以逗号分隔；保存时排序并去重，最多 64 项。</small></label></section>}

            {isTextLike && (
              <>
                <section className="model-form-section">
                  <h3>模型能力</h3>
                  <div className="checkbox-grid">
                    <label className="checkbox-field"><input type="checkbox" checked={supportsVision} disabled={category !== "multimodal"} onChange={(event) => setSupportsVision(event.target.checked)} /><span>支持视觉</span></label>
                    <label className="checkbox-field"><input type="checkbox" checked={supportsStructuredOutput} onChange={(event) => setSupportsStructuredOutput(event.target.checked)} /><span>结构化输出</span></label>
                    <label className="checkbox-field"><input type="checkbox" checked={supportsFunctionCalling} onChange={(event) => setSupportsFunctionCalling(event.target.checked)} /><span>Function Calling</span></label>
                  </div>
                </section>
                <section className="model-form-section">
                  <h3>标准生成参数</h3>
                  <p>这些字段保持 OpenAI 标准语义，不会写入 extra_body。</p>
                  <div className="settings-form-grid settings-form-grid--numbers">
                    <NumberField label="上下文窗口" value={contextWindow} onChange={setContextWindow} min="1" />
                    <NumberField label="最大输出 Token" value={maxTokens} onChange={setMaxTokens} min="1" />
                    <NumberField label="温度" value={temperature} onChange={setTemperature} min="0" max="2" step="0.1" />
                    <NumberField label="top_p" value={topP} onChange={setTopP} min="0" max="1" step="0.05" />
                    <NumberField label="频率惩罚" value={frequencyPenalty} onChange={setFrequencyPenalty} min="-2" max="2" step="0.1" />
                    <NumberField label="存在惩罚" value={presencePenalty} onChange={setPresencePenalty} min="-2" max="2" step="0.1" />
                  </div>
                </section>
                <section className="model-form-section model-form-section--extra-body">
                  <div className="extra-body-parameters-heading">
                    <div>
                      <h3>extra_body 参数</h3>
                      <p>当前协议：{selectedProtocol === "responses" ? "Responses" : "Chat Completions"}。每个默认值会按所选类型直接加入请求。</p>
                    </div>
                    <button className="button button--quiet" type="button" disabled={extraBodyParameters.length >= 32} onClick={() => setExtraBodyParameters((current) => [...current, newExtraBodyParameterDraft()])}><Plus size={14} />添加参数</button>
                  </div>
                  {extraBodyParameters.length === 0 ? (
                    <div className="extra-body-parameters-empty">未配置扩展参数，请按模型接口文档按需添加。</div>
                  ) : (
                    <div className="extra-body-parameters">{extraBodyParameters.map((parameter, index) => <ExtraBodyParameterEditor key={index} index={index} parameter={parameter} onChange={(value) => updateExtraBodyParameter(index, value)} onDelete={() => setExtraBodyParameters((current) => current.filter((_, parameterIndex) => parameterIndex !== index))} />)}</div>
                  )}
                </section>
              </>
            )}
            <div className="dialog-actions model-dialog__actions">
              {error && <p className="form-error model-dialog__error" role="alert" aria-live="polite">{error}</p>}
              <Dialog.Close className="button button--secondary" disabled={submitting}>取消</Dialog.Close>
              <button className="button button--primary" type="submit" disabled={submitting}>{submitting && <LoaderCircle className="is-spinning" size={14} />}{submitting ? "保存中…" : "保存模型"}</button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function NumberField({ label, value, onChange, min, max, step }: { label: string; value: string; onChange: (value: string) => void; min?: string; max?: string; step?: string }) {
  return <label className="field-label">{label}<input type="number" min={min} max={max} step={step} value={value} onChange={(event) => onChange(event.target.value)} /></label>;
}

function integerOrNull(value: string, label: string): number | null {
  const parsed = optionalNumber(value);
  if (parsed !== null && (!Number.isSafeInteger(parsed) || parsed <= 0)) throw new Error(`${label} 必须是正整数`);
  return parsed;
}

function formatUpdatedAt(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "—" : date.toLocaleString();
}

function rangedNumberOrNull(value: string, label: string, minimum: number, maximum: number): number | null {
  const parsed = optionalNumber(value);
  if (parsed !== null && (parsed < minimum || parsed > maximum)) {
    throw new Error(`${label}必须在 ${minimum} 到 ${maximum} 之间`);
  }
  return parsed;
}

function ExtraBodyParameterEditor({ index, parameter, onChange, onDelete }: { index: number; parameter: ExtraBodyParameterDraft; onChange: (value: ExtraBodyParameterDraft) => void; onDelete: () => void }) {
  const options = parameter.optionsText.split(/\r?\n/).map((option) => option.trim()).filter(Boolean);
  const updateOptions = (optionsText: string) => {
    const nextOptions = optionsText.split(/\r?\n/).map((option) => option.trim()).filter(Boolean);
    onChange({
      ...parameter,
      optionsText,
      defaultText: parameter.valueType === "singleSelect" && !nextOptions.includes(parameter.defaultText) ? "" : parameter.defaultText,
      defaultMulti: parameter.defaultMulti.filter((value) => nextOptions.includes(value)),
    });
  };
  const defaultControl = (() => {
    switch (parameter.valueType) {
      case "text":
        return <label className="field-label">默认值<input value={parameter.defaultText} onChange={(event) => onChange({ ...parameter, defaultText: event.target.value })} /></label>;
      case "number":
        return <label className="field-label">默认值<input type="number" step="any" value={parameter.defaultText} onChange={(event) => onChange({ ...parameter, defaultText: event.target.value })} /></label>;
      case "boolean":
        return <div className="field-label"><span>默认值</span><label className="checkbox-field extra-body-boolean"><input type="checkbox" checked={parameter.defaultBoolean} onChange={(event) => onChange({ ...parameter, defaultBoolean: event.target.checked })} /><span>{parameter.defaultBoolean ? "true（启用）" : "false（禁用）"}</span></label></div>;
      case "json":
        return <label className="field-label settings-form-grid__wide">默认值 JSON<textarea className="json-editor json-editor--small" spellCheck={false} value={parameter.defaultText} onChange={(event) => onChange({ ...parameter, defaultText: event.target.value })} /></label>;
      case "singleSelect":
        return <label className="field-label">默认值<select value={parameter.defaultText} disabled={options.length === 0} onChange={(event) => onChange({ ...parameter, defaultText: event.target.value })}><option value="">{options.length === 0 ? "请先填写选项" : "请选择默认值"}</option>{options.map((option, optionIndex) => <option key={`${option}:${optionIndex}`} value={option}>{option}</option>)}</select></label>;
      case "multiSelect":
        return <fieldset className="extra-body-multiselect settings-form-grid__wide" disabled={options.length === 0}><legend>默认值</legend>{options.length === 0 ? <small>请先填写选项</small> : <div className="checkbox-grid checkbox-grid--compact">{options.map((option, optionIndex) => <label className="checkbox-field" key={`${option}:${optionIndex}`}><input type="checkbox" checked={parameter.defaultMulti.includes(option)} onChange={(event) => onChange({ ...parameter, defaultMulti: event.target.checked ? [...parameter.defaultMulti, option] : parameter.defaultMulti.filter((value) => value !== option) })} /><span>{option}</span></label>)}</div>}</fieldset>;
    }
  })();
  return (
    <div className="extra-body-parameter">
      <div className="extra-body-parameter__heading"><strong>参数 {index + 1}</strong><button className="icon-button icon-button--destructive" type="button" aria-label={`删除 extra_body 参数 ${index + 1}`} onClick={onDelete}><Trash2 size={14} /></button></div>
      <div className="settings-form-grid">
        <label className="field-label">键<input maxLength={80} placeholder="例如 enable_thinking" value={parameter.key} onChange={(event) => onChange({ ...parameter, key: event.target.value })} /></label>
        <label className="field-label">类型<select value={parameter.valueType} onChange={(event) => onChange(changeExtraBodyParameterType(parameter, event.target.value as ExtraBodyValueType))}>{extraBodyValueTypes.map((valueType) => <option key={valueType} value={valueType}>{extraBodyValueTypeLabels[valueType]}</option>)}</select></label>
        <label className="field-label settings-form-grid__wide">描述<input maxLength={240} placeholder="说明参数用途和可接受值" value={parameter.description} onChange={(event) => onChange({ ...parameter, description: event.target.value })} /></label>
        {(parameter.valueType === "singleSelect" || parameter.valueType === "multiSelect") && <label className="field-label">选项（每行一项）<textarea className="extra-body-options-editor" spellCheck={false} value={parameter.optionsText} onChange={(event) => updateOptions(event.target.value)} /></label>}
        {defaultControl}
      </div>
    </div>
  );
}
