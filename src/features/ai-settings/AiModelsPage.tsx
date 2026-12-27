import {
  readPageMetadata, runWorkspaceOperation, usePageMetadata, usePageValue, useSettingsResidency,
  useWorkspaceLease, useWorkspaceVisible,
} from "../../lib/workspace-resources";
import { SearchField } from "../../components/ui/SearchField";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import * as Tabs from "../../components/ui/ResponsiveTabs";
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type FormEvent,
  type ReactNode,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import openAiSummaryModels from "../../../agent-runtime/src/openai-summary-models.json";
import {
  closestCenter,
  type CollisionDetection,
  type DragEndEvent,
  type Modifier,
} from "@dnd-kit/core";
import { DragDropContext, DragHandle, useSortableDrag } from "../../components/ui/DragDrop";
import {
  SortableContext,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import {
  Check,
  ChevronDown,
  ChevronRight,
  ClipboardPaste,
  Copy,
  Cpu,
  Download,
  FileText,
  GitBranchPlus,
  LoaderCircle,
  Minus,
  Pencil,
  Plus,
  RotateCcw,
  Star,
  Trash2,
  Zap,
} from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";
import { useSearchParams } from "react-router-dom";
import { toast } from "sonner";

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
  ElementButton as Button,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  showSaveSuccessToast,
  SettingsEntry,
  Slider,
  ToggleGroup,
} from "../../components/ui";
import {
  commands,
  DEFAULT_CHAT_CONTEXT_WINDOW,
  type AiApiFormat,
  type AiModel,
  type AiModelCategory,
  type AiModelConfig,
  type ImageProtocol,
  type AiIcon,
  type AiProvider,
  type AiProviderTestResult,
  type RemoteAiModel,
  type ExtraBodyValueType,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import { decodeExtraBodyClipboard, encodeExtraBodyClipboard } from "./extra-body-clipboard";
import {
  changeExtraBodyArrayItemType,
  changeExtraBodyArrayBehavior,
  changeExtraBodyValueType,
  categoryLabels,
  categoryPurpose,
  categorySupportsModelTest,
  contextWindowInput,
  createExtraBodyJsonPreview,
  createDefaultModelConfig,
  newModelDefaults,
  createRemoteModelRequest,
  extraBodyArrayBehavior,
  extraBodyArrayBehaviorLabels,
  extraBodyArrayItemTypes,
  extraBodyDraftsToParameters,
  extraBodyParameterToDraft,
  extraBodyValueTypeLabels,
  extraBodyValueTypes,
  maxExtraBodyCollectionItems,
  maxExtraBodyParameters,
  maxExtraBodyValueDepth,
  newExtraBodyArrayItemDraft,
  newExtraBodyObjectItemDraft,
  newExtraBodyParameterDraft,
  modelOrderAfterDrop,
  optionalNumber,
  parseContextWindow,
  parseDimensions,
  purposeLabels,
  type ExtraBodyArrayItemType,
  type ExtraBodyArrayBehavior,
  type ExtraBodyParameterDraft,
  type ExtraBodyValueDraft,
  type ContextWindowUnit,
} from "./model-config";
import { AiEntityIcon, AiIconField, AiIconName } from "./AiEntityIcon";
import { AiSettingsPagination } from "./AiSettingsPagination";
import { pageItems } from "./ai-settings-pagination";
import {
  countModels, facetGroupValue, FacetFilterSection, FilterPill, formatContextWindow, ModelCapabilityList,
  ModelFilterPopover, normalizeFacetSelection, shortApiFormatLabel, useModelFilters, type ModelFilterPosition,
} from "./ModelFilters";
import { useSettingsOperation } from "../../lib/settings-operation";
import { selectedTestModels } from "./model-pool-test";
import { ModelTestProgressDialog, type ModelTestReport } from "./ModelTestProgressDialog";
import { providerApiFormatLabel } from "./provider-form";
import { RemoteModelDialog } from "./RemoteModelDialog";
import {
  aiModelQueryKey,
  aiProviderQueryKey,
  invalidateAiModelsAndProviders,
} from "./queries";
const categories: readonly AiModelCategory[] = ["text", "multimodal", "image", "embedding", "reranker"];

type EditorState =
  | { kind: "new"; providerId: string; modelId: string }
  | { kind: "edit"; model: AiModel };

const path = "/settings/ai/models";

export function AiModelsPage() {
  const visible = useWorkspaceVisible();
  const queryClient = useQueryClient();
  const [searchParams, setSearchParams] = useSearchParams();
  const modelsQuery = useQuery({
    enabled: visible,
    queryKey: aiModelQueryKey,
    queryFn: () => commandData(commands.listAiModels()),
  });
  const providersQuery = useQuery({
    enabled: visible,
    queryKey: aiProviderQueryKey,
    queryFn: () => commandData(commands.listAiProviders()),
  });
  const [providerFilters, setProviderFilterState] = useState<Set<string>>(() =>
    searchParams.has("provider") ? providerFiltersFromSearchParams(searchParams) :
      new Set(readPageMetadata<string[]>(path, "providers", [])),
  );
  const [currentPage, setCurrentPage] = usePageValue(path, "page", 1);
  const [excluded, setExcluded] = useState(() => new Set(readPageMetadata<string[]>(path, "excluded", [])));
  usePageMetadata(path, "excluded", [...excluded]);
  usePageMetadata(path, "providers", [...providerFilters]);
  const resetSelection = () => {
    setExcluded(new Set());
    setCurrentPage(1);
  };
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [deleteModel, setDeleteModel] = useState<AiModel | null>(null);
  const [busy, setBusy] = useState(false);
  const [testingModelIds, setTestingModelIds] = useState<Set<string>>(() => new Set());
  const [catalog, setCatalog] = useState<{
    provider: AiProvider;
    apiKeyId?: string | null;
    apiKeyLabel?: string | null;
    models: RemoteAiModel[];
    truncated: boolean;
  } | null>(null);
  const [fetchingProviderIds, setFetchingProviderIds] = useState<Set<string>>(() => new Set());
  const [testResult, setTestResult] = useState<AiProviderTestResult | null>(null);

  const models = modelsQuery.data ?? [];
  const providers = providersQuery.data ?? [];
  const params = useRef(searchParams.toString());
  useEffect(() => {
    if (params.current === searchParams.toString()) return;
    params.current = searchParams.toString();
    setProviderFilterState(providerFiltersFromSearchParams(searchParams));
    resetSelection();
  }, [searchParams]);

  const setProviderFilters = (values: string[]) => {
    const selected = normalizeFacetSelection(providerFilters, values);
    setProviderFilterState(selected);
    resetSelection();
    const next = new URLSearchParams(searchParams);
    if (selected.size === 0) next.delete("provider");
    else next.set("provider", [...selected].join(","));
    setSearchParams(next, { replace: true });
  };

  const batch = useSettingsOperation(path, ["modelBatch"], value => {
    if (value.status === "cancelled") {
      toast.info(`测试已取消，已完成 ${value.models.length} 项`);
    } else if (value.error) toast.error(value.error.message);
    else {
      const failed = value.models.filter(item => item.failure !== null).length;
      const summary = `测试完成，可用 ${value.models.length - failed}，不可用 ${failed}`;
      if (failed) toast.warning(summary);
      else toast.success(summary);
    }
  });
  const running = batch.pending;
  const report = useMemo<ModelTestReport | null>(() => {
    const snapshot = batch.value;
    if (!snapshot?.modelIds.length || !modelsQuery.data) return null;
    const byId = new Map(modelsQuery.data.map(model => [model.id, model]));
    return {
      models: snapshot.modelIds.map(id => byId.get(id) ?? {
        id, displayName: "模型已移除", providerName: "配置已变更", modelId: "", icon: null, providerIcon: null,
      }),
      results: new Map(snapshot.models.map(item => [item.id, item.failure])),
      cancelled: snapshot.status === "cancelled" || snapshot.status === "failed",
    };
  }, [batch.value, modelsQuery.data]);
  const batchTesting = new Set(batch.value?.testing);
  const [manualResults, setManualResults] = useState(() => new Map<string, string | null>());
  const failures = useMemo(() => {
    const pending = new Map<string, string>();
    report?.results.forEach((failure, id) => { if (failure !== null) pending.set(id, failure); });
    manualResults.forEach((failure, id) => {
      if (failure === null) pending.delete(id);
      else pending.set(id, failure);
    });
    return pending;
  }, [manualResults, report]);
  const [unavailableOnly, setUnavailableOnly] = usePageValue(path, "unavailableOnly", false);

  const unavailableCount = countModels(models, model => failures.has(model.id));
  const filters = useModelFilters(models, providers, providerFilters, resetSelection, () => setProviderFilters([]),
    readPageMetadata<ModelFilterPosition | undefined>(path, "filters", undefined));
  usePageMetadata<ModelFilterPosition>(path, "filters", {
    categories: [...filters.categoryFilters], formats: [...filters.apiFormatFilters],
    capabilities: [...filters.capabilityFilters], includeUnset: filters.includeUnsetContextWindow,
    range: filters.contextWindowRange,
  });
  useSettingsResidency(path, busy || testingModelIds.size || fetchingProviderIds.size ? "pending" :
    editor || deleteModel || catalog || testResult ? "dirty" : "clean");
  // Single-probe diagnostics are independent of the current hosted batch.
  useWorkspaceLease(path, manualResults.size > 0);
  useWorkspaceLease(path, filters.search !== "", "dirty");
  const { search, changeSearch, categoryFilters, updateCategoryFilters, providersById } = filters;
  const resetFilters = () => {
    setUnavailableOnly(false);
    filters.resetFilters();
  };
  const filteredModels = unavailableOnly
    ? filters.filteredModels.filter(model => failures.has(model.id))
    : filters.filteredModels;
  // Filter before pagination. The dialog holds a snapshot even if a successful retest removes a row.
  const testable = filteredModels.filter(model => categorySupportsModelTest(model.category));
  const selected = selectedTestModels(filteredModels, excluded);
  const toggleTest = (id: string, checked: boolean) => setExcluded(current => {
    const next = new Set(current);
    if (checked) next.delete(id);
    else next.add(id);
    return next;
  });
  const modelPage = useMemo(() => pageItems(filteredModels, currentPage), [currentPage, filteredModels]);

  useEffect(() => {
    if (modelsQuery.data && providersQuery.data && currentPage !== modelPage.currentPage) {
      setCurrentPage(modelPage.currentPage);
    }
  }, [currentPage, modelPage.currentPage, modelsQuery.data, providersQuery.data]);

  const invalidateModels = async () => {
    await invalidateAiModelsAndProviders(queryClient);
  };

  const runAction = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    try {
      await action();
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  const saveModel = async (value: {
    providerId: string;
    apiKeyId: string | null;
    modelId: string;
    displayName: string;
    icon: AiIcon | null;
    category: AiModelCategory;
    isDefault: boolean;
    config: AiModelConfig;
  }) => {
    if (!editor) return;
    const creating = editor.kind === "new";
    if (creating) {
      await commandData(commands.createAiModel(value));
    } else {
      await commandData(commands.updateAiModel({ id: editor.model.id, ...value }));
    }
    if (editor.kind === "edit") recordResult(editor.model.id, null);
    setEditor(null);
    await invalidateModels();
    showSaveSuccessToast(creating ? "模型已创建。" : "模型配置已保存。");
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
          apiKeyId: model.apiKeyId ?? null,
          modelId: model.modelId,
          displayName: model.displayName,
          icon: model.icon,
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

  const fetchModels = async (provider: AiProvider, apiKeyId?: string | null) => {
    if (fetchingProviderIds.has(provider.id)) return;
    setFetchingProviderIds((current) => new Set(current).add(provider.id));
    try {
      const result = await commandData(commands.fetchAiProviderModels({ providerId: provider.id, apiKeyId: apiKeyId ?? null }));
      const selectedKey = apiKeyId ? (provider.apiKeys ?? []).find((entry) => entry.id === apiKeyId) : undefined;
      setCatalog({
        provider,
        apiKeyId: apiKeyId ?? null,
        apiKeyLabel: selectedKey?.label ?? null,
        models: result.models,
        truncated: result.truncated,
      });
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setFetchingProviderIds((current) => {
        const next = new Set(current);
        next.delete(provider.id);
        return next;
      });
    }
  };

  const addRemoteModel = async (providerId: string, modelId: string, apiKeyId?: string | null): Promise<AiModel> =>
    runWorkspaceOperation(path, async () => {
      const created = await commandData(
        commands.createAiModel(createRemoteModelRequest(providerId, modelId, catalog?.provider.modelPrefix, apiKeyId)),
      );
      await invalidateModels();
      return created;
    });

  const removeRemoteModel = async (modelId: string) =>
    runWorkspaceOperation(path, async () => {
      await commandData(commands.deleteAiModel({ modelId }));
      await invalidateModels();
    });

  const recordResult = (id: string, failure: string | null) => {
    setManualResults(current => {
      const next = new Map(current);
      if (failure === null && !report?.results.get(id)) next.delete(id);
      else next.set(id, failure);
      return next;
    });
  };

  const testSelected = async () => {
    if (running || testingModelIds.size || !selected.length) return;
    const targets = selected.map(model => ({
      id: model.id, modelVersion: model.updatedAt, providerVersion: providersById.get(model.providerId)?.updatedAt ?? "",
    }));
    if (targets.some(target => !target.providerVersion)) {
      toast.error("供应商配置尚未载入，请刷新后重试");
      return;
    }
    if (!await batch.start({ kind: "modelBatch", request: targets })) return;
    setManualResults(() => {
      const previous = new Map<string, string | null>(failures);
      for (const item of targets) previous.delete(item.id);
      return previous;
    });
  };

  const lastResult = report && !running && (
    <Button type="text" className="settings-action settings-action--quiet" onClick={() => batch.setOpen(true)}>
      查看上次结果
    </Button>
  );

  const testModel = async (model: AiModel) => {
    if (running || testingModelIds.has(model.id)) return;
    setTestingModelIds((current) => new Set(current).add(model.id));
    try {
      const result = await commandData(commands.testAiModel({ modelId: model.id }));
      recordResult(model.id, null);
      setTestResult(result);
    } catch (error) {
      recordResult(model.id, errorMessage(error));
      toast.error(errorMessage(error));
    } finally {
      setTestingModelIds((current) => {
        const next = new Set(current);
        next.delete(model.id);
        return next;
      });
    }
  };

  return (
    <section className="ai-settings ai-settings--model-pool" aria-labelledby="models-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="models-heading">模型池</h2>
          <p>配置前台可选模型、场景默认项、能力及厂商扩展参数。</p>
        </div>
        <Button
          className="settings-action settings-action--quiet"
          disabled={!running && (busy || testingModelIds.size > 0 || !selected.length)}
          title={running ? "查看模型测试进度" : "测试当前筛选结果中勾选的模型，图像模型暂不支持测试"}
          onClick={() => running ? (batch.value ? batch.setOpen(true) : batch.reconnect()) : void testSelected()}
        >
          {running ? <LoaderCircle className="is-spinning" size={15} /> : <Zap size={15} />}
          {running && report ? `测试中 ${report.results.size}/${report.models.length}` : `测试所选模型 (${selected.length})`}
        </Button>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              className="el-button settings-action settings-action--primary"
              type="button"
              disabled={running || providers.length === 0}
              title={providers.length ? undefined : "请先添加模型供应商"}
            >
              <Plus size={15} aria-hidden="true" />
              新增模型
              <ChevronDown size={14} aria-hidden="true" />
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" sideOffset={6} collisionPadding={8}>
            {providers.map((provider) => (
              <DropdownMenuItem key={provider.id} onSelect={() => void fetchModels(provider)}>
                <Download size={14} aria-hidden="true" />
                从 {provider.name} 获取
              </DropdownMenuItem>
            ))}
            <DropdownMenuItem
              onSelect={() => setEditor({ kind: "new", providerId: providers[0]?.id ?? "", modelId: "" })}
            >
              <Pencil size={14} aria-hidden="true" />
              手动添加模型
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </header>

      {report && batch.entry?.open && (
        <ModelTestProgressDialog report={report} testing={batchTesting} onClose={() => batch.setOpen(false)}
          onCancel={() => void batch.cancel()} cancelling={batch.cancelling} />
      )}
      <div className="settings-list-toolbar">
        <ToggleGroup
          aria-label="按模型分类筛选"
          variant="plain"
          className="model-filter-pills settings-facets"
          type="single"
          value={unavailableOnly ? "unavailable" : [...categoryFilters][0] ?? "all"}
          onValueChange={value => {
            if (!value) return;
            setUnavailableOnly(value === "unavailable");
            updateCategoryFilters(value === "unavailable" ? [] : [value]);
          }}
        >
          <FilterPill value="all" label="全部" count={models.length} />
          {categories.map((category) => {
            return (
              <FilterPill
                key={category}
                value={category}
                label={categoryLabels[category].replace(/模型$/, "")}
                count={countModels(models, (model) => model.category === category)}
              />
            );
          })}
          <FilterPill value="unavailable" label="不可用" count={unavailableCount} />
        </ToggleGroup>
        <SearchField
          className="model-pool-search"
          aria-label="搜索模型"
          placeholder="搜索模型或供应商"
          value={search}
          onValueChange={changeSearch}
        />
        <ModelFilterPopover filters={{ ...filters, filteredModels, resetFilters, hasActiveFilters: filters.hasActiveFilters || unavailableOnly }}>
          <FacetFilterSection title="供应商">
            <ToggleGroup
              aria-label="按供应商筛选"
              className="model-filter-pills"
              type="multiple"
              value={facetGroupValue(providerFilters)}
              onValueChange={setProviderFilters}
            >
              <FilterPill value="all" label="全部供应商" count={models.length} />
              {providers.map((provider) => (
                <FilterPill
                  key={provider.id}
                  value={provider.id}
                  label={provider.name}
                  count={countModels(models, (model) => model.providerId === provider.id)}
                />
              ))}
            </ToggleGroup>
          </FacetFilterSection>
        </ModelFilterPopover>
      </div>
      {modelsQuery.isLoading || providersQuery.isLoading ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />
          正在读取模型池…
        </div>
      ) : modelsQuery.isError || providersQuery.isError ? (
        <div className="settings-state settings-state--error">
          {errorMessage(modelsQuery.error ?? providersQuery.error)}
        </div>
      ) : models.length === 0 ? (
        <div className="empty-panel settings-empty">
          <Cpu size={28} aria-hidden="true" />
          <h3>模型池为空</h3>
          <p>
            {providers.length ? "从供应商获取模型，或手动添加真实模型 ID。" : "请先在模型供应商页面完成配置。"}
          </p>
          {lastResult}
        </div>
      ) : filteredModels.length === 0 ? (
        <div className="settings-state empty-panel">
          <span>没有符合当前筛选条件的模型。</span>
          {lastResult}
          <Button className="settings-action settings-action--quiet" size="small" onClick={resetFilters}>
            <RotateCcw size={13} aria-hidden="true" />
            重置筛选
          </Button>
        </div>
      ) : (
        <>
          <div className="model-test-selection">
            <label>
              <input type="checkbox" aria-label="全选筛选结果中的可测试模型"
                checked={selected.length > 0 && selected.length === testable.length}
                ref={input => { if (input) input.indeterminate = selected.length > 0 && selected.length < testable.length; }}
                disabled={running || !testable.length}
                onChange={event => setExcluded(event.target.checked ? new Set() : new Set(testable.map(model => model.id)))} />
              全选筛选结果
            </label>
            <span>已选 {selected.length} / {testable.length} 个可测试模型</span>
            {testable.length < filteredModels.length && <span>图像模型暂不支持测试</span>}
            {lastResult}
          </div>
          <DragDropContext
            modifiers={verticalDragModifiers}
            collisionDetection={samePurposeCollisionDetection}
            onDragEnd={handleSortEnd}
          >
            <SortableContext
              items={modelPage.items.map((model) => model.id)}
              strategy={verticalListSortingStrategy}
            >
              {modelPage.items.map((model) => {
                const provider = providersById.get(model.providerId);
                return (
                <SortableModelRow
                  key={model.id}
                  model={model}
                  apiFormat={provider?.apiFormat}
                  showApiKeyLabel={(provider?.apiKeys?.length ?? 0) > 1}
                  disabled={busy || running || testingModelIds.has(model.id)}
                  checked={categorySupportsModelTest(model.category) && !excluded.has(model.id)}
                  onCheck={checked => toggleTest(model.id, checked)}
                  failure={failures.get(model.id)}
                  testing={testingModelIds.has(model.id) || batchTesting.has(model.id)}
                  onTest={() => void testModel(model)}
                  onMakeDefault={() => void makeDefault(model)}
                  onEdit={() => setEditor({ kind: "edit", model })}
                  onDelete={() => setDeleteModel(model)}
                />
                );
              })}
            </SortableContext>
          </DragDropContext>
          <AiSettingsPagination
            ariaLabel="模型池分页"
            currentPage={modelPage.currentPage}
            total={filteredModels.length}
            onCurrentPageChange={setCurrentPage}
          />
        </>
      )}
      {editor && (
        <ModelDialog
          key={editor.kind === "edit" ? editor.model.id : `${editor.providerId}:${editor.modelId}`}
          editor={editor}
          providers={providers}
          onClose={() => {
            setEditor(null);
          }}
          onSave={value => runWorkspaceOperation(path, () => saveModel(value))}
        />
      )}

      {catalog && (
        <RemoteModelDialog
          catalog={catalog}
          configuredModels={models}
          onOpenChange={(open) => !open && setCatalog(null)}
          onAdd={addRemoteModel}
          onRemove={removeRemoteModel}
        />
      )}

      <TestResultDialog
        result={testResult}
        models={models}
        onOpenChange={(open) => !open && setTestResult(null)}
      />

      <AlertDialog.Root open={deleteModel !== null} onOpenChange={(open) => !open && setDeleteModel(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
          <AlertDialog.Content className="dialog-content dialog-content--small settings-confirm">
            <AlertDialog.Title>删除模型配置</AlertDialog.Title>
            <AlertDialog.Description>
              将从模型池删除
              {deleteModel && (
                <AiIconName icon={deleteModel.icon} kind="model" modelId={deleteModel.modelId} providerIcon={deleteModel.providerIcon}>
                  “{deleteModel.displayName}”
                </AiIconName>
              )}
              ，不会删除供应商或远端模型。
            </AlertDialog.Description>
            <div className="dialog-actions">
              <AlertDialog.Cancel className="el-button settings-action settings-action--quiet">
                取消
              </AlertDialog.Cancel>
              <AlertDialog.Action
                className="el-button settings-action settings-action--delete"
                onClick={() => void confirmDelete()}
              >
                确认删除
              </AlertDialog.Action>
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

type ModelItemProps = {
  model: AiModel;
  apiFormat: AiApiFormat | undefined;
  showApiKeyLabel?: boolean;
  disabled: boolean;
  testing: boolean;
  checked: boolean;
  onCheck: (checked: boolean) => void;
  failure: string | undefined;
  onTest: () => void;
  onMakeDefault: () => void;
  onEdit: () => void;
  onDelete: () => void;
};

function SortableModelRow({
  model,
  apiFormat,
  showApiKeyLabel = false,
  disabled,
  testing,
  checked,
  onCheck,
  failure,
  onTest,
  onMakeDefault,
  onEdit,
  onDelete,
}: ModelItemProps) {
  const {
    attributes,
    listeners,
    setActivatorNodeRef,
    setNodeRef,
    style: dragStyle,
    dragSource,
  } = useSortableDrag({
    id: model.id,
    disabled,
    data: { purpose: model.purpose },
    preview: {
      label: model.displayName,
      icon: <AiEntityIcon icon={model.icon} kind="model" modelId={model.modelId} providerIcon={model.providerIcon} size={16} />,
    },
  });
  const style: CSSProperties = { ...dragStyle, position: "relative" };

  return (
    <div className="drag-owner" ref={setNodeRef} style={style} data-drag-source={dragSource}>
      <SettingsEntry
        name={model.displayName}
        disabled={disabled}
        onEdit={onEdit}
        icon={<AiEntityIcon icon={model.icon} kind="model" modelId={model.modelId} providerIcon={model.providerIcon} size={24} />}
        isDefault={model.isDefault}
        detail={
          <span data-model-category={model.category} title={model.modelId + (apiFormat ? " · " + providerApiFormatLabel(apiFormat) : "")}>
            {[
              model.providerName,
              showApiKeyLabel && model.apiKeyLabel && `Key: ${model.apiKeyLabel}`,
              categoryLabels[model.category],
              apiFormat && shortApiFormatLabel(apiFormat),
              model.config.contextWindow && formatContextWindow(model.config.contextWindow),
              model.modelId !== model.displayName && model.modelId,
            ]
              .filter(Boolean)
              .join(" · ")}
          </span>
        }
        actions={[
          {
            label: "设为" + purposeLabels[model.purpose] + "默认",
            icon: Star,
            disabled: model.isDefault,
            run: onMakeDefault,
          },
          ...(categorySupportsModelTest(model.category) ? [{ label: "测试模型", icon: Zap, run: onTest }] : []),
          { label: "删除", icon: Trash2, destructive: true, run: onDelete },
        ]}
        handle={<>
          <input type="checkbox" className="model-test-check" checked={checked}
            aria-label={`选择测试 ${model.displayName}（${model.providerName}）`}
            title={categorySupportsModelTest(model.category) ? "选择测试" : "图像模型暂不支持测试"}
            disabled={disabled || !categorySupportsModelTest(model.category)}
            onChange={event => onCheck(event.target.checked)} />
          <DragHandle
            ref={setActivatorNodeRef}
            disabled={disabled}
            aria-label={`拖拽调整 ${model.displayName} 排序，当前第 ${model.sortOrder + 1} 位`}
            title="拖动调整模型顺序"
            {...attributes}
            {...listeners}
          />
        </>}
      >
        {failure && !testing && <span className="settings-entry__status" title={failure}>不可用</span>}
        {testing ? (
          <LoaderCircle className="is-spinning" size={15} aria-label="正在测试" />
        ) : (
          <ModelCapabilityList capabilities={model.config.capabilities} />
        )}
      </SettingsEntry>
    </div>
  );
}

function providerFiltersFromSearchParams(searchParams: URLSearchParams): Set<string> {
  const values = searchParams
    .getAll("provider")
    .flatMap((value) => value.split(","))
    .map((value) => value.trim())
    .filter(Boolean);
  return new Set(values);
}

function ModelDialog({ editor, providers, onClose, onSave }: { editor: EditorState; providers: AiProvider[]; onClose: () => void; onSave: (value: { providerId: string; apiKeyId: string | null; modelId: string; displayName: string; icon: AiIcon | null; category: AiModelCategory; isDefault: boolean; config: AiModelConfig }) => Promise<void> }) {
  const existing = editor.kind === "edit" ? editor.model : null;
  const { category: initialCategory, config: initialConfig } = existing ?? newModelDefaults();
  const initialProviderId = editor.kind === "edit" ? editor.model.providerId : editor.providerId;
  const initialProvider = providers.find((provider) => provider.id === (initialProviderId || providers[0]?.id));
  const initialModelId = editor.kind === "edit" ? editor.model.modelId : editor.modelId;
  const initialContextWindow = contextWindowInput(initialConfig.contextWindow);
  const [providerId, setProviderId] = useState(initialProviderId || providers[0]?.id || "");
  const [apiKeyId, setApiKeyId] = useState<string>(
    existing?.apiKeyId ?? initialProvider?.apiKeys?.[0]?.id ?? "",
  );
  const [modelId, setModelId] = useState(initialModelId);
  const [displayName, setDisplayName] = useState(existing?.displayName ?? initialModelId);
  const [icon, setIcon] = useState<AiIcon | null>(existing?.icon ?? null);
  const [category, setCategory] = useState<AiModelCategory>(initialCategory);
  const [isDefault, setIsDefault] = useState(existing?.isDefault ?? false);
  const [supportsVision, setSupportsVision] = useState(initialConfig.capabilities.supportsVision);
  const [supportsStructuredOutput, setSupportsStructuredOutput] = useState(initialConfig.capabilities.supportsStructuredOutput);
  const [supportsFunctionCalling, setSupportsFunctionCalling] = useState(initialConfig.capabilities.supportsFunctionCalling);
  const [contextWindow, setContextWindow] = useState(initialContextWindow.amount);
  const [contextWindowUnit, setContextWindowUnit] = useState<ContextWindowUnit>(initialContextWindow.unit);
  const [maxTokens, setMaxTokens] = useState(initialConfig.generation.maxTokens?.toString() ?? "");
  const [temperature, setTemperature] = useState(initialConfig.generation.temperature?.toString() ?? "");
  const [topP, setTopP] = useState(initialConfig.generation.topP?.toString() ?? "");
  const [frequencyPenalty, setFrequencyPenalty] = useState(initialConfig.generation.frequencyPenalty?.toString() ?? "");
  const [presencePenalty, setPresencePenalty] = useState(initialConfig.generation.presencePenalty?.toString() ?? "");
  const [dimensions, setDimensions] = useState(initialConfig.embeddingDimensions.join(", "));
  const [extraBodyEditor, setExtraBodyEditor] = useState(() => ({
    parameters: (initialConfig.extraBodyParameters ?? []).map(extraBodyParameterToDraft),
    pendingPaste: null as ExtraBodyParameterDraft[] | null,
  }));
  const { parameters: extraBodyParameters, pendingPaste } = extraBodyEditor;
  const [clipboardBusy, setClipboardBusy] = useState(false);
  const extraBodyActions = useRef<HTMLDivElement>(null);
  const [submitting, setSubmitting] = useState(false);
  useSettingsResidency(path, submitting || clipboardBusy ? "pending" : null);
  const [imageProtocol, setImageProtocol] = useState<ImageProtocol>(initialConfig.imageProtocol ?? "openAi");
  const isImage = category === "image";
  const isTextLike = category === "text" || category === "multimodal";
  const extraBodyPreview = useMemo(
    () => createExtraBodyJsonPreview(extraBodyParameters),
    [extraBodyParameters],
  );

  const selectedProvider = providers.find((provider) => provider.id === providerId);
  const selectedProtocol = selectedProvider?.apiFormat;
  const appReasoningSummary = selectedProtocol === "responses"
    && selectedProvider?.baseUrl.replace(/\/+$/, "") === "https://api.openai.com/v1"
    && openAiSummaryModels.includes(modelId.trim());

  const setExtraBodyParameters = (update: (current: ExtraBodyParameterDraft[]) => ExtraBodyParameterDraft[]) => {
    setExtraBodyEditor((current) => ({ ...current, parameters: update(current.parameters) }));
  };

  const handleExtraBodyClipboard = async (action: "copy" | "paste") => {
    setClipboardBusy(true);
    try {
      if (action === "copy") {
        await navigator.clipboard.writeText(encodeExtraBodyClipboard(extraBodyParameters));
        toast.success("已复制 extra_body 配置");
      } else {
        const pasted = decodeExtraBodyClipboard(await navigator.clipboard.readText());
        setExtraBodyEditor((current) => current.parameters.length
          ? { ...current, pendingPaste: pasted }
          : { parameters: pasted, pendingPaste: null });
      }
    } catch (clipboardError) {
      toast.error(action === "copy" ? "无法复制 extra_body 配置" : "无法粘贴 extra_body 配置", {
        description: errorMessage(clipboardError),
      });
    } finally {
      setClipboardBusy(false);
    }
  };

  const updateExtraBodyParameter = (index: number, value: ExtraBodyParameterDraft) => {
    setExtraBodyParameters((current) => current.map((parameter, parameterIndex) => parameterIndex === index ? value : parameter));
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (clipboardBusy) return;
    try {
      if (!providerId || !modelId.trim() || !displayName.trim()) throw new Error("请填写供应商、模型 ID 和显示名称");
      const baseConfig = createDefaultModelConfig();
      const parameters = isTextLike || isImage ? extraBodyDraftsToParameters(extraBodyParameters) : [];
      const parsedContextWindow = isTextLike ? parseContextWindow(contextWindow, contextWindowUnit) : null;
      const parsedMaxTokens = isTextLike ? integerOrNull(maxTokens, "最大输出 Token") : null;
      if (parsedMaxTokens !== null && parsedMaxTokens > 1_000_000) throw new Error("最大输出 Token 不能超过 1,000,000");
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
        ...(isImage ? { imageProtocol, extraBodyParameters: parameters } : {}),
        embeddingDimensions: category === "embedding" ? parseDimensions(dimensions) : [],
      };
      setSubmitting(true);
      const effectiveApiKeyId =
        selectedProvider && !selectedProvider.oauthService && (selectedProvider.apiKeys?.length ?? 0) > 0
          ? apiKeyId || selectedProvider.apiKeys?.[0]?.id || null
          : null;
      await onSave({
        providerId,
        apiKeyId: effectiveApiKeyId,
        modelId: modelId.trim(),
        displayName: displayName.trim(),
        icon,
        category,
        isDefault,
        config,
      });
    } catch (submitError) {
      toast.error(errorMessage(submitError));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog.Root open onOpenChange={(open) => !open && !submitting && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content model-dialog">
          <form noValidate onSubmit={(event) => void submit(event)}>
            <div className="dialog-heading">
              <div><Dialog.Title>{existing ? "编辑模型" : "新增模型"}</Dialog.Title><Dialog.Description>模型 ID 用于真实请求，显示名称用于前台切换。</Dialog.Description></div>
              <DialogCloseButton aria-label="关闭" title="关闭" />
            </div>
            <div className="model-dialog__body">
              <section className="model-form-section">
                <h3>基础信息</h3>
                <div className="settings-form-grid">
                  <div className="field-label"><span>供应商</span>
                    <Select value={providerId} onValueChange={(nextProviderId) => {
                      setProviderId(nextProviderId);
                      const nextProvider = providers.find((provider) => provider.id === nextProviderId);
                      setApiKeyId(nextProvider?.oauthService ? "" : (nextProvider?.apiKeys?.[0]?.id ?? ""));
                    }}>
                      <SelectTrigger className="w-full"><SelectValue /></SelectTrigger>
                      <SelectContent>
                        {providers.map((provider) => <SelectItem key={provider.id} value={provider.id}>{provider.name}</SelectItem>)}
                      </SelectContent>
                    </Select>
                  </div>
                  {selectedProvider && !selectedProvider.oauthService && (selectedProvider.apiKeys?.length ?? 0) > 0 && (
                    <div className="field-label"><span>绑定 API Key</span>
                      <Select
                        value={apiKeyId || selectedProvider.apiKeys?.[0]?.id || ""}
                        onValueChange={setApiKeyId}
                      >
                        <SelectTrigger aria-label="绑定 API Key" className="w-full"><SelectValue /></SelectTrigger>
                        <SelectContent>
                          {(selectedProvider.apiKeys ?? []).map((entry) => (
                            <SelectItem key={entry.id} value={entry.id}>
                              {entry.label}（{entry.modelCount} 个模型）
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    </div>
                  )}
                  <div className="field-label"><span>模型分类</span>
                    <Select value={category} onValueChange={(value) => {
                      if (value === category) return;
                      setCategory(value as AiModelCategory);
                      setSupportsVision(value === "multimodal");
                      if (value === "multimodal") {
                        setSupportsStructuredOutput(true);
                        setSupportsFunctionCalling(true);
                      }
                    }}>
                      <SelectTrigger className="w-full"><SelectValue /></SelectTrigger>
                      <SelectContent>
                        {categories.map((entry) => <SelectItem key={entry} value={entry}>{categoryLabels[entry]}</SelectItem>)}
                      </SelectContent>
                    </Select>
                  </div>
                  <label className="field-label">真实模型 ID
                    <input
                      className="settings-field-control"
                      maxLength={256}
                      value={modelId}
                      onChange={(event) => {
                        const nextValue = event.target.value;
                        setModelId(nextValue);
                        if (!displayName || (!existing && displayName === modelId)) setDisplayName(nextValue);
                      }}
                    />
                  </label>
                  <label className="field-label">显示名称
                    <input
                      className="settings-field-control"
                      maxLength={120}
                      value={displayName}
                      onChange={(event) => setDisplayName(event.target.value)}
                    />
                  </label>
                  <AiIconField label="模型图标" value={icon} modelId={modelId} providerIcon={selectedProvider?.icon} onChange={setIcon} />
                  <label className="checkbox-field settings-form-grid__wide"><input type="checkbox" checked={isDefault} onChange={(event) => setIsDefault(event.target.checked)} /><span>设为“{purposeLabels[categoryPurpose(category)]}”场景默认模型</span></label>
                </div>
              </section>

              {category === "embedding" && <section className="model-form-section"><h3>向量配置</h3><label className="field-label">支持的维度列表<input className="settings-field-control" placeholder="例如：768, 1024, 1536" value={dimensions} onChange={(event) => setDimensions(event.target.value)} /><small>正整数，以逗号分隔；保存时排序并去重，最多 64 项。</small></label></section>}

              {isImage && (
                <section className="model-form-section">
                  <div className="field-label">
                    <span>生图协议</span>
                    <Select value={imageProtocol} onValueChange={value => setImageProtocol(value as ImageProtocol)}>
                      <SelectTrigger className="w-full" aria-label="生图协议"><SelectValue /></SelectTrigger>
                      <SelectContent>
                        <SelectItem value="openAi">OpenAI Images（GPT 生图）</SelectItem>
                        <SelectItem value="gemini">Google Gemini（generateContent）</SelectItem>
                        <SelectItem value="custom">自定义参数（兼容 Images 接口）</SelectItem>
                      </SelectContent>
                    </Select>
                    <small>{imageProtocol === "gemini"
                      ? "使用 /models/{模型 ID}:generateContent 和 x-goog-api-key。Google 官方地址可填 https://generativelanguage.googleapis.com/v1beta。"
                      : "文生图使用 /images/generations，参考图使用 /images/edits，返回 b64_json。"}</small>
                  </div>
                </section>
              )}
              {(isTextLike || isImage) && (
                <>
                  {isTextLike && <section className="model-form-section">
                    <h3>模型能力</h3>
                    <div className="checkbox-grid">
                      <label className="checkbox-field"><input type="checkbox" checked={supportsVision} disabled={category !== "multimodal"} onChange={(event) => setSupportsVision(event.target.checked)} /><span>支持视觉理解</span></label>
                      <label className="checkbox-field"><input type="checkbox" checked={supportsStructuredOutput} onChange={(event) => setSupportsStructuredOutput(event.target.checked)} /><span>结构化输出</span></label>
                      <label className="checkbox-field"><input type="checkbox" checked={supportsFunctionCalling} onChange={(event) => setSupportsFunctionCalling(event.target.checked)} /><span>Function Calling</span></label>
                    </div>
                  </section>}
                  <Tabs.Root key={isImage ? "image" : "chat"} defaultValue={isImage ? "extra" : "standard"} className="model-parameters">
                    <Tabs.List aria-label="模型参数" className="settings-inline-tabs">
                      {isTextLike && <Tabs.Trigger value="standard">标准参数</Tabs.Trigger>}
                      <Tabs.Trigger value="extra">extra_body 参数</Tabs.Trigger>
                    </Tabs.List>
                    {isTextLike && <Tabs.Content value="standard" className="model-parameters__panel">
                      <p>拖动滑杆或输入精确值。留空沿用默认值，同名 extra_body 参数优先。{selectedProtocol === "anthropicMessages" && "Agent 根据模型使用应用默认值，未识别模型或窗口较小时使用最多 4096 的兼容值。普通对话沿用兼容值。"}{appReasoningSummary && "推理摘要为应用默认自动请求，同名 extra_body 参数可覆盖。"}</p>
                      <div className="settings-form-grid settings-form-grid--numbers">
                        <ContextWindowField value={contextWindow} unit={contextWindowUnit} onChange={setContextWindow} onUnitChange={setContextWindowUnit} />
                        <NumberField label="最大输出 Token" value={maxTokens} onChange={setMaxTokens} min={1} max={1_000_000} step={1} initial={1} placeholder={selectedProtocol === "anthropicMessages" ? "应用默认" : "供应商默认"} />
                        <NumberField label="温度" value={temperature} onChange={setTemperature} min={0} max={2} initial={1} />
                        <NumberField label="top_p" value={topP} onChange={setTopP} min={0} max={1} initial={1} />
                        <NumberField label="频率惩罚" value={frequencyPenalty} onChange={setFrequencyPenalty} min={-2} max={2} initial={0} />
                        <NumberField label="存在惩罚" value={presencePenalty} onChange={setPresencePenalty} min={-2} max={2} initial={0} />
                      </div>
                    </Tabs.Content>}
                    <Tabs.Content value="extra" className="model-parameters__panel model-form-section--extra-body">
                      <div className="extra-body-parameters-heading">
                        <div>
                          {isImage ? <p>{imageProtocol === "gemini"
                            ? "可添加 generationConfig 对象，嵌套 imageConfig、temperature 等参数。命令中的比例和分辨率选择“模型默认”时沿用这里的配置，手动选择时优先使用本次选择。"
                            : imageProtocol === "custom"
                              ? "仅自动发送 model、prompt 和参考图。按接口需要添加 size、response_format 等字段，数量由生图命令控制。"
                              : "可配置 size、background 等字段。自定义参数优先，同名的质量和格式控件将隐藏。"} 可选数组会显示在生图命令旁。</p> : <p>当前协议：{selectedProtocol === "responses" ? "Responses" : selectedProtocol === "anthropicMessages" ? "Anthropic Messages" : selectedProtocol === "gemini" ? "Gemini GenerateContent" : "Chat Completions"}。支持类型化 Object/Array 与最多 4 层嵌套，配置值会直接加入请求并覆盖同名标准字段。</p>}
                        </div>
                        <div className="extra-body-parameters-heading__actions" ref={extraBodyActions}>
                          <Button
                            className="settings-action settings-action--quiet"
                            disabled={submitting || clipboardBusy || extraBodyParameters.length === 0 || !!extraBodyPreview.error}
                            size="small"
                            onClick={() => void handleExtraBodyClipboard("copy")}
                          >
                            <Copy size={14} aria-hidden="true" />复制配置
                          </Button>
                          <Button
                            className="settings-action settings-action--quiet extra-body-parameters-heading__paste"
                            disabled={submitting || clipboardBusy}
                            size="small"
                            onClick={() => void handleExtraBodyClipboard("paste")}
                          >
                            <ClipboardPaste size={14} aria-hidden="true" />粘贴配置
                          </Button>
                          <Button
                            className="settings-action settings-action--quiet"
                            disabled={extraBodyParameters.length >= maxExtraBodyParameters}
                            size="small"
                            onClick={() => setExtraBodyParameters((current) => [...current, newExtraBodyParameterDraft()])}
                          >
                            <Plus size={14} aria-hidden="true" />添加参数
                          </Button>
                        </div>
                      </div>
                      {extraBodyParameters.length === 0 ? (
                        <div className="extra-body-parameters-empty">未配置扩展参数，请按模型接口文档按需添加。</div>
                      ) : (
                        <div className="extra-body-tree">
                          <div className="extra-body-tree__columns" aria-hidden="true">
                            <span />
                            <span>参数名</span>
                            <span>参数类型</span>
                            <span>参数值</span>
                            <span>操作</span>
                          </div>
                          <div className="extra-body-parameters">{extraBodyParameters.map((parameter, index) => <ExtraBodyParameterEditor key={index} index={index} parameter={parameter} onChange={(value) => updateExtraBodyParameter(index, value)} onDelete={() => setExtraBodyParameters((current) => current.filter((_, parameterIndex) => parameterIndex !== index))} />)}</div>
                        </div>
                      )}
                      <div className={`extra-body-json-preview${extraBodyPreview.error ? " extra-body-json-preview--invalid" : ""}`}>
                        <div className="extra-body-json-preview__heading">
                          <strong>最终 JSON 预览</strong>
                          <span>{extraBodyPreview.error ? "配置待完善" : "将直接合并到请求体"}</span>
                        </div>
                        {extraBodyPreview.error ? (
                          <p className="extra-body-json-preview__error" role="status" aria-live="polite">{extraBodyPreview.error}</p>
                        ) : (
                          <pre tabIndex={0} aria-label="extra_body 最终 JSON"><code>{extraBodyPreview.json}</code></pre>
                        )}
                      </div>
                    </Tabs.Content>
                  </Tabs.Root>
                </>
              )}
            </div>
            <AlertDialog.Root open={(isTextLike || isImage) && pendingPaste !== null} onOpenChange={(open) => {
              if (!open) setExtraBodyEditor((current) => ({ ...current, pendingPaste: null }));
            }}>
              <AlertDialog.Portal>
                <AlertDialog.Overlay className="dialog-overlay" />
                <AlertDialog.Content className="dialog-content dialog-content--small settings-confirm" onCloseAutoFocus={(event) => {
                  const pasteButton = extraBodyActions.current?.querySelector<HTMLButtonElement>(".extra-body-parameters-heading__paste");
                  if (pasteButton) {
                    event.preventDefault();
                    pasteButton.focus();
                  }
                }}>
                  <AlertDialog.Title>替换 extra_body 参数配置</AlertDialog.Title>
                  <AlertDialog.Description>粘贴会替换当前编辑的 {extraBodyParameters.length} 个参数。保存模型后生效。</AlertDialog.Description>
                  <div className="dialog-actions">
                    <AlertDialog.Cancel className="el-button settings-action settings-action--quiet">取消</AlertDialog.Cancel>
                    <AlertDialog.Action
                      className="el-button settings-action settings-action--primary"
                      onClick={() => setExtraBodyEditor((current) => current.pendingPaste
                        ? { parameters: current.pendingPaste, pendingPaste: null }
                        : current)}
                    >
                      替换
                    </AlertDialog.Action>
                  </div>
                </AlertDialog.Content>
              </AlertDialog.Portal>
            </AlertDialog.Root>
            <div className="dialog-actions model-dialog__actions">
              <Dialog.Close className="el-button settings-action settings-action--quiet" disabled={submitting}>取消</Dialog.Close>
              <Button
                className="settings-action settings-action--primary"
                disabled={submitting || clipboardBusy}
                nativeType="submit"
              >
                {submitting && <LoaderCircle className="is-spinning" size={14} />}
                {submitting ? "保存中…" : "保存模型"}
              </Button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function NumberField({ label, value, onChange, min, max, step = 0.01, initial, placeholder, unitControl }: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  min: number;
  max: number;
  step?: number;
  initial: number;
  placeholder?: string;
  unitControl?: ReactNode;
}) {
  const selected = value && Number.isFinite(Number(value)) ? Number(value) : initial;
  return (
    <div className="model-parameter">
      <div className="model-parameter__heading">
        <span>{label}</span>
        <input className="settings-field-control" type="number" aria-label={label}
          min={min} max={unitControl ? undefined : max} step={step === 1 ? 1 : "any"}
          placeholder={placeholder ?? "默认 " + initial}
          value={value} onChange={(event) => onChange(event.target.value)} />
        {unitControl}
      </div>
      <Slider aria-label={label + "滑杆"} min={min} max={max} step={step}
        data-unset={!value || undefined}
        value={[Math.min(max, Math.max(min, selected))]}
        onValueChange={([next]) => { if (next !== undefined) onChange(String(next)); }} />
    </div>
  );
}

function ContextWindowField({ value, unit, onChange, onUnitChange }: { value: string; unit: ContextWindowUnit; onChange: (value: string) => void; onUnitChange: (unit: ContextWindowUnit) => void }) {
  const divisor = unit === "m" ? 1_000_000 : 1_000;
  const initial = DEFAULT_CHAT_CONTEXT_WINDOW / divisor;
  // Keep the slider useful for common windows while allowing any valid u32 in the input.
  const [upperTokens, setUpperTokens] = useState(() =>
    Math.max(1_000_000, DEFAULT_CHAT_CONTEXT_WINDOW, Math.ceil(Number(value) * divisor || 0)),
  );
  const expandRange = (amount: string, nextUnit: ContextWindowUnit) => {
    const tokens = Number(amount) * (nextUnit === "m" ? 1_000_000 : 1_000);
    if (Number.isFinite(tokens) && tokens > upperTokens) setUpperTokens(Math.ceil(tokens));
  };
  return (
    <NumberField label="上下文窗口" value={value}
      onChange={(next) => { expandRange(next, unit); onChange(next); }}
      min={1 / divisor} max={Math.min(upperTokens, 4_294_967_295) / divisor} step={1 / divisor}
      initial={initial} unitControl={
        <Select value={unit} onValueChange={(next) => {
          if (next !== "k" && next !== "m") return;
          expandRange(value, next);
          onUnitChange(next);
        }}>
          <SelectTrigger aria-label="上下文窗口单位"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="k">K · 千</SelectItem>
            <SelectItem value="m">M · 百万</SelectItem>
          </SelectContent>
        </Select>
      } />
  );
}

function TestResultDialog({ result, models, onOpenChange }: { result: AiProviderTestResult | null; models: readonly AiModel[]; onOpenChange: (open: boolean) => void }) {
  const testedModel = result
    ? models.find((model) => model.providerId === result.providerId && model.modelId === result.modelId)
    : null;
  const resultCopy = result
    ? result.evidence === "embedding"
      ? { description: "向量接口请求成功并返回了有效向量。", protocol: "Embeddings", evidence: "向量数据" }
      : result.evidence === "rerank"
        ? { description: "重排序接口请求成功并将相关文本排在首位。", protocol: "Rerank", evidence: "排序结果" }
        : {
            description: "协议请求成功并收到了可用的流式增量。",
            protocol: result.apiFormat === "responses"
              ? "Responses"
              : result.apiFormat === "anthropicMessages"
                ? "Anthropic Messages"
                : result.apiFormat === "gemini" ? "Gemini GenerateContent" : "Chat Completions",
            evidence: result.evidence === "reasoning" ? "推理增量" : "文本增量",
          }
    : null;
  return (
    <Dialog.Root open={result !== null} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small settings-test">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>模型测试成功</Dialog.Title>
              <Dialog.Description>{resultCopy?.description}</Dialog.Description>
            </div>
            <DialogCloseButton aria-label="关闭" title="关闭" />
          </div>
          <div className="test-result">
            <Check size={22} aria-hidden="true" />
            <dl>
              <div><dt>模型</dt><dd><AiIconName icon={testedModel?.icon} kind="model" modelId={result?.modelId} providerIcon={testedModel?.providerIcon}>{testedModel?.displayName ?? result?.modelId}</AiIconName></dd></div>
              <div><dt>耗时</dt><dd>{result?.latencyMs} ms</dd></div>
              <div><dt>协议</dt><dd>{resultCopy?.protocol}</dd></div>
              <div><dt>依据</dt><dd>{resultCopy?.evidence}</dd></div>
              <div><dt>响应</dt><dd>{result?.responseExcerpt}</dd></div>
            </dl>
          </div>
          <div className="dialog-actions">
            <Dialog.Close className="el-button settings-action settings-action--primary">完成</Dialog.Close>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function integerOrNull(value: string, label: string): number | null {
  const parsed = optionalNumber(value);
  if (parsed !== null && (!Number.isSafeInteger(parsed) || parsed <= 0)) throw new Error(`${label} 必须是正整数`);
  return parsed;
}

function rangedNumberOrNull(value: string, label: string, minimum: number, maximum: number): number | null {
  const parsed = optionalNumber(value);
  if (parsed !== null && (parsed < minimum || parsed > maximum)) {
    throw new Error(`${label}必须在 ${minimum} 到 ${maximum} 之间`);
  }
  return parsed;
}

function ExtraBodyParameterEditor({ index, parameter, onChange, onDelete }: { index: number; parameter: ExtraBodyParameterDraft; onChange: (value: ExtraBodyParameterDraft) => void; onDelete: () => void }) {
  return (
    <div className="extra-body-parameter">
      <ExtraBodyValueEditor
        depth={1}
        descriptionControl={(
          <ExtraBodyDescription
            label={`参数 ${index + 1} 的参数名描述`}
            value={parameter.description}
            onChange={(description) => onChange({ ...parameter, description })}
          />
        )}
        label={`参数 ${index + 1}`}
        nameControl={(
          <input
            aria-label={`extra_body 参数 ${index + 1} 的名称`}
            maxLength={80}
            placeholder="输入参数名"
            value={parameter.key}
            onChange={(event) => onChange({ ...parameter, key: event.target.value })}
          />
        )}
        value={parameter.value}
        onChange={(value) => onChange({ ...parameter, value })}
        onDelete={onDelete}
      />
    </div>
  );
}

const extraBodyValueTypeMarks: Record<ExtraBodyValueType, string> = {
  string: "str.",
  integer: "123",
  number: "1.2",
  boolean: "✓",
  object: "{ }",
  array: "[ ]",
};

function ExtraBodyTypeLabel({ valueType, arrayItemType }: { valueType: ExtraBodyValueType; arrayItemType?: ExtraBodyArrayItemType }) {
  return (
    <>
      <span className="extra-body-type__mark" data-type={valueType} aria-hidden="true">
        {extraBodyValueTypeMarks[valueType]}
      </span>
      <span className="extra-body-type__label">{extraBodyValueTypeLabels[valueType]}</span>
      {valueType === "array" && arrayItemType && (
        <small>{extraBodyValueTypeLabels[arrayItemType]}</small>
      )}
    </>
  );
}

function ExtraBodyTypeSelect({ value, editable, label, onChange }: { value: ExtraBodyValueDraft; editable: boolean; label: string; onChange: (value: ExtraBodyValueDraft) => void }) {
  if (!editable) {
    return (
      <div className="extra-body-type extra-body-type--readonly" aria-label={`${label} 类型为 ${extraBodyValueTypeLabels[value.valueType]}`}>
        <ExtraBodyTypeLabel valueType={value.valueType} />
      </div>
    );
  }

  const selectArrayType = (itemType: ExtraBodyArrayItemType) => {
    const arrayValue = value.valueType === "array"
      ? value
      : changeExtraBodyValueType(value, "array");
    onChange(changeExtraBodyArrayItemType(arrayValue, itemType));
  };

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button className="extra-body-type extra-body-type--trigger" type="button" aria-label={`设置 ${label} 的类型`}>
          <ExtraBodyTypeLabel
            valueType={value.valueType}
            {...(value.valueType === "array" ? { arrayItemType: value.arrayItemType } : {})}
          />
          <ChevronDown className="extra-body-type__chevron" size={15} aria-hidden="true" />
        </button>
      </DropdownMenuTrigger>
        <DropdownMenuContent className="extra-body-type-menu" align="start" sideOffset={4} collisionPadding={8}>
          {extraBodyValueTypes.filter((valueType) => valueType !== "array").map((valueType) => (
            <DropdownMenuItem
              className="extra-body-type-menu__item"
              key={valueType}
              onSelect={() => onChange(changeExtraBodyValueType(value, valueType))}
            >
              <ExtraBodyTypeLabel valueType={valueType} />
              {value.valueType === valueType && <Check className="extra-body-type-menu__check" size={14} aria-hidden="true" />}
            </DropdownMenuItem>
          ))}
          <DropdownMenuSub>
            <DropdownMenuSubTrigger className="extra-body-type-menu__item">
              <ExtraBodyTypeLabel valueType="array" />
              {value.valueType === "array" && <Check className="extra-body-type-menu__check" size={14} aria-hidden="true" />}
            </DropdownMenuSubTrigger>
              <DropdownMenuSubContent className="extra-body-type-menu" sideOffset={6} alignOffset={-4} collisionPadding={8}>
                {extraBodyArrayItemTypes.map((itemType) => (
                  <DropdownMenuItem
                    className="extra-body-type-menu__item"
                    key={itemType}
                    onSelect={() => selectArrayType(itemType)}
                  >
                    <ExtraBodyTypeLabel valueType={itemType} />
                    {value.valueType === "array" && value.arrayItemType === itemType && (
                      <Check className="extra-body-type-menu__check" size={14} aria-hidden="true" />
                    )}
                  </DropdownMenuItem>
                ))}
              </DropdownMenuSubContent>
          </DropdownMenuSub>
        </DropdownMenuContent>
    </DropdownMenu>
  );
}

function ExtraBodyDescription({ label, value, onChange }: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  const action = `${value.trim() ? "编辑" : "添加"}${label}`;
  return (
    <Popover>
      <PopoverTrigger
        className="extra-body-tree__description"
        type="button"
        aria-label={action}
        title={action}
        data-has-description={value.trim() ? "" : undefined}
      >
        <FileText size={15} aria-hidden="true" />
      </PopoverTrigger>
      <PopoverContent align="start" className="extra-body-description-popover" aria-label={label}>
        <label>
          <span>中文描述（可选）</span>
          <input maxLength={240} value={value} onChange={(event) => onChange(event.target.value)} />
        </label>
      </PopoverContent>
    </Popover>
  );
}

type ExtraBodyValueEditorProps = {
  depth: number;
  descriptionControl?: ReactNode;
  label: string;
  nameControl: ReactNode;
  value: ExtraBodyValueDraft;
  onChange: (value: ExtraBodyValueDraft) => void;
  onDelete: () => void;
  showType?: boolean;
  defaultControl?: ReactNode;
};

function ExtraBodyValueEditor({ depth, descriptionControl, label, nameControl, value, onChange, onDelete, showType = true, defaultControl }: ExtraBodyValueEditorProps) {
  const [expanded, setExpanded] = useState(true);
  const atDepthLimit = depth >= maxExtraBodyValueDepth;
  const isObject = value.valueType === "object";
  const isArray = value.valueType === "array";
  const isCollection = isObject || isArray;
  const itemCount = isObject ? value.objectItems.length : isArray ? value.arrayItems.length : 0;
  const collectionLimitReached = itemCount >= maxExtraBodyCollectionItems;

  const updateObjectItem = (index: number, item: ExtraBodyValueDraft, key?: string) => {
    onChange({
      ...value,
      objectItems: value.objectItems.map((current, itemIndex) => itemIndex === index ? { key: key ?? current.key, value: item } : current),
    });
  };

  const addCollectionItem = () => {
    if (!isCollection || atDepthLimit || collectionLimitReached) return;
    setExpanded(true);
    if (isObject) {
      onChange({ ...value, objectItems: [...value.objectItems, newExtraBodyObjectItemDraft()] });
      return;
    }
    const item = newExtraBodyArrayItemDraft(value.arrayItemType);
    if (value.arraySelectionMode === "single" && !value.arrayItems.some((entry) => entry.itemDefaultSelected)) {
      item.itemDefaultSelected = true;
    }
    onChange({
      ...value,
      arrayItems: [...value.arrayItems, item],
    });
  };

  const updateArrayItem = (index: number, item: ExtraBodyValueDraft) => {
    onChange({
      ...value,
      arrayItems: value.arrayItems.map((current, itemIndex) => itemIndex === index ? item : current),
    });
  };

  const removeArrayItem = (index: number) => {
    const remaining = value.arrayItems.filter((_, itemIndex) => itemIndex !== index);
    const arrayItems = value.arraySelectionMode === "single"
      && remaining.length > 0
      && !remaining.some((item) => item.itemDefaultSelected)
      ? remaining.map((item, itemIndex) => itemIndex === 0
        ? { ...item, itemDefaultSelected: true }
        : item)
      : remaining;
    onChange({ ...value, arrayItems });
  };

  const setArrayItemDefault = (index: number, selected: boolean) => {
    onChange({
      ...value,
      arrayItems: value.arrayItems.map((item, itemIndex) => ({
        ...item,
        itemDefaultSelected: value.arraySelectionMode === "single"
          ? itemIndex === index
          : itemIndex === index
            ? selected
            : item.itemDefaultSelected,
      })),
    });
  };

  const valueControl = (() => {
    switch (value.valueType) {
      case "string":
        return <input aria-label={`${label} 的 string 值`} placeholder="输入 string 值" value={value.stringValue} onChange={(event) => onChange({ ...value, stringValue: event.target.value })} />;
      case "integer":
        return <input aria-label={`${label} 的 integer 值`} type="number" step="1" placeholder="输入整数" value={value.integerText} onChange={(event) => onChange({ ...value, integerText: event.target.value })} />;
      case "number":
        return <input aria-label={`${label} 的 Number 值`} type="number" step="any" placeholder="输入数值" value={value.numberText} onChange={(event) => onChange({ ...value, numberText: event.target.value })} />;
      case "boolean":
        return (
          <Select value={String(value.booleanValue)} onValueChange={(selected) => onChange({ ...value, booleanValue: selected === "true" })}>
            <SelectTrigger className="w-full" aria-label={`${label} 的 Boolean 值`}><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="true">true</SelectItem>
              <SelectItem value="false">false</SelectItem>
            </SelectContent>
          </Select>
        );
      case "object":
        return <span className="extra-body-tree__collection-summary">{itemCount} 个子项</span>;
      case "array":
        return (
          <Select
            value={extraBodyArrayBehavior(value)}
            onValueChange={(selected) => onChange(changeExtraBodyArrayBehavior(value, selected as ExtraBodyArrayBehavior))}
          >
            <SelectTrigger className="w-full" aria-label={`${label} 的数组选择方式`}><SelectValue /></SelectTrigger>
            <SelectContent>
            {(Object.entries(extraBodyArrayBehaviorLabels) as [ExtraBodyArrayBehavior, string][]).map(([behavior, behaviorLabel]) => (
              <SelectItem key={behavior} value={behavior}>{behaviorLabel} · {itemCount} 项</SelectItem>
            ))}
            </SelectContent>
          </Select>
        );
    }
  })();

  return (
    <div className="extra-body-tree__node" data-depth={depth} data-collection={isCollection ? "true" : "false"}>
      <div className="extra-body-tree__row">
        {isCollection ? (
          <button
            className="extra-body-tree__toggle"
            type="button"
            aria-expanded={expanded}
            aria-label={`${expanded ? "收起" : "展开"}${label}`}
            onClick={() => setExpanded((current) => !current)}
          >
            {expanded ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
          </button>
        ) : (
          <span className="extra-body-tree__toggle-placeholder" />
        )}
        <div className="extra-body-tree__name">
          {nameControl}
          {descriptionControl}
        </div>
        <ExtraBodyTypeSelect value={value} editable={showType} label={label} onChange={onChange} />
        <div className="extra-body-tree__value">{valueControl}</div>
        <div className="extra-body-tree__actions">
          {defaultControl}
          {isCollection && (
            <button
              className="extra-body-tree__action"
              type="button"
              disabled={atDepthLimit || collectionLimitReached}
              title={atDepthLimit ? `最多允许 ${maxExtraBodyValueDepth} 层嵌套` : undefined}
              aria-label={`为 ${label} 添加${isObject ? "子项" : "元素"}`}
              onClick={addCollectionItem}
            >
              <GitBranchPlus size={15} />
            </button>
          )}
          <button className="extra-body-tree__action" type="button" aria-label={`删除 ${label}`} onClick={onDelete}>
            <Minus size={15} />
          </button>
        </div>
      </div>

      {isCollection && expanded && (
        <div className="extra-body-tree__children">
          {itemCount === 0 && (
            <button
              className="extra-body-tree__empty"
              type="button"
              disabled={atDepthLimit}
              onClick={addCollectionItem}
            >
              {atDepthLimit ? `已达到 ${maxExtraBodyValueDepth} 层嵌套上限` : `暂无${isObject ? "子项" : "元素"}，点击添加`}
            </button>
          )}
          {isObject && value.objectItems.map((item, index) => (
            <ExtraBodyValueEditor
              depth={depth + 1}
              key={index}
              label={`${label}.${item.key || `子项 ${index + 1}`}`}
              nameControl={(
                <input
                  aria-label={`${label} 的子项 ${index + 1} 名称`}
                  maxLength={80}
                  placeholder="输入参数名"
                  value={item.key}
                  onChange={(event) => updateObjectItem(index, item.value, event.target.value)}
                />
              )}
              descriptionControl={(
                <ExtraBodyDescription
                  label={`${label} 的子项 ${index + 1} 的键描述`}
                  value={item.value.itemDescription}
                  onChange={(itemDescription) => updateObjectItem(index, { ...item.value, itemDescription })}
                />
              )}
              value={item.value}
              onChange={(itemValue) => updateObjectItem(index, itemValue)}
              onDelete={() => onChange({ ...value, objectItems: value.objectItems.filter((_, itemIndex) => itemIndex !== index) })}
            />
          ))}
          {isArray && value.arrayItems.map((item, index) => (
            <ExtraBodyValueEditor
              depth={depth + 1}
              key={item.itemId || index}
              label={`${label}[${index}]`}
              nameControl={<span className="extra-body-tree__array-index">元素 {index + 1}</span>}
              descriptionControl={(
                <ExtraBodyDescription
                  label={`${label} 的元素 ${index + 1} 描述`}
                  value={item.itemDescription}
                  onChange={(itemDescription) => updateArrayItem(index, { ...item, itemDescription })}
                />
              )}
              defaultControl={value.arraySelectionMode === "fixed" ? undefined : (
                <label className="extra-body-tree__default" title="设为默认选项">
                  <input
                    type={value.arraySelectionMode === "single" ? "radio" : "checkbox"}
                    name={value.arraySelectionMode === "single" ? `extra-body-default-${value.arrayControlId}` : undefined}
                    checked={item.itemDefaultSelected}
                    onChange={(event) => setArrayItemDefault(index, event.target.checked)}
                  />
                  <span>默认</span>
                </label>
              )}
              showType={false}
              value={item}
              onChange={(itemValue) => updateArrayItem(index, itemValue)}
              onDelete={() => removeArrayItem(index)}
            />
          ))}
        </div>
      )}
    </div>
  );
}
