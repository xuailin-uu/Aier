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
  rectSortingStrategy,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  ArrowUpDown,
  Binary,
  Braces,
  Check,
  ChevronDown,
  ChevronRight,
  ClipboardPaste,
  Copy,
  Cpu,
  Download,
  Eye,
  FileText,
  GitBranchPlus,
  GripVertical,
  Images,
  LayoutGrid,
  List,
  LoaderCircle,
  Minus,
  Pencil,
  Plus,
  RotateCcw,
  Search,
  Star,
  Trash2,
  Wrench,
  X,
  Zap,
  type LucideIcon,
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
  Slider,
  ToggleGroup,
  ToggleGroupItem,
} from "../../components/ui";
import {
  commands,
  DEFAULT_CHAT_CONTEXT_WINDOW,
  type AiApiFormat,
  type AiModel,
  type AiModelCapabilities,
  type AiModelCategory,
  type AiModelConfig,
  type AiIcon,
  type AiProvider,
  type AiProviderTestResult,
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
import { providerApiFormatLabel, providerApiFormatOptions } from "./provider-form";
import { RemoteModelDialog } from "./RemoteModelDialog";
import {
  aiModelQueryKey,
  aiProviderQueryKey,
  invalidateAiModelsAndProviders,
} from "./queries";
const categories: readonly AiModelCategory[] = ["text", "multimodal", "image", "embedding", "reranker"];

const categoryIcons: Record<AiModelCategory, LucideIcon> = {
  text: FileText,
  multimodal: Images,
  image: Images,
  embedding: Binary,
  reranker: ArrowUpDown,
};

type CapabilityFilter = keyof AiModelCapabilities;
type ModelViewMode = "grid" | "table";

const capabilityOptions = [
  { value: "supportsVision", label: "视觉理解", icon: Eye },
  { value: "supportsStructuredOutput", label: "结构化输出", icon: Braces },
  { value: "supportsFunctionCalling", label: "工具调用", icon: Wrench },
] as const satisfies readonly {
  value: CapabilityFilter;
  label: string;
  icon: LucideIcon;
}[];

const unlimitedContextWindow = Number.MAX_SAFE_INTEGER;

type EditorState =
  | { kind: "new"; providerId: string; modelId: string }
  | { kind: "edit"; model: AiModel };

export function AiModelsPage() {
  const queryClient = useQueryClient();
  const [searchParams, setSearchParams] = useSearchParams();
  const modelsQuery = useQuery({
    queryKey: aiModelQueryKey,
    queryFn: () => commandData(commands.listAiModels()),
  });
  const providersQuery = useQuery({
    queryKey: aiProviderQueryKey,
    queryFn: () => commandData(commands.listAiProviders()),
  });
  const [providerFilters, setProviderFilterState] = useState<Set<string>>(
    () => providerFiltersFromSearchParams(searchParams),
  );
  const [categoryFilters, setCategoryFilters] = useState<Set<AiModelCategory>>(() => new Set());
  const [apiFormatFilters, setApiFormatFilters] = useState<Set<AiApiFormat>>(() => new Set());
  const [capabilityFilters, setCapabilityFilters] = useState<Set<CapabilityFilter>>(() => new Set());
  const [includeUnsetContextWindow, setIncludeUnsetContextWindow] = useState(true);
  const [contextWindowRange, setContextWindowRange] = useState<[number, number]>([
    0,
    unlimitedContextWindow,
  ]);
  const [viewMode, setViewMode] = useState<ModelViewMode>("grid");
  const [search, setSearch] = useState("");
  const [currentPage, setCurrentPage] = useState(1);
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [deleteModel, setDeleteModel] = useState<AiModel | null>(null);
  const [busy, setBusy] = useState(false);
  const [testingModelIds, setTestingModelIds] = useState<Set<string>>(() => new Set());
  const [notice, setNotice] = useState<string | null>(null);
  const [catalog, setCatalog] = useState<{ provider: AiProvider; models: { id: string }[]; truncated: boolean } | null>(null);
  const [fetchingProviderIds, setFetchingProviderIds] = useState<Set<string>>(() => new Set());
  const [testResult, setTestResult] = useState<AiProviderTestResult | null>(null);
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 6 } }));

  const models = modelsQuery.data ?? [];
  const providers = providersQuery.data ?? [];
  const providersById = useMemo(
    () => new Map(providers.map((provider) => [provider.id, provider])),
    [providers],
  );
  const maxConfiguredContextWindow = useMemo(
    () => Math.max(0, ...models.map((model) => model.config.contextWindow ?? 0)),
    [models],
  );
  const contextWindowStep = contextSliderStep(maxConfiguredContextWindow);
  const contextWindowSliderMax = Math.max(
    contextWindowStep,
    Math.ceil(maxConfiguredContextWindow / contextWindowStep) * contextWindowStep,
  );
  const contextWindowSliderValue: [number, number] = [
    Math.min(contextWindowRange[0], contextWindowSliderMax),
    contextWindowRange[1] === unlimitedContextWindow
      ? contextWindowSliderMax
      : Math.min(contextWindowRange[1], contextWindowSliderMax),
  ];

  useEffect(() => {
    setProviderFilterState(providerFiltersFromSearchParams(searchParams));
    setCurrentPage(1);
  }, [searchParams]);

  const setProviderFilters = (values: string[]) => {
    const selected = normalizeFacetSelection(providerFilters, values);
    setProviderFilterState(selected);
    setCurrentPage(1);
    const next = new URLSearchParams(searchParams);
    if (selected.size === 0) next.delete("provider");
    else next.set("provider", [...selected].join(","));
    setSearchParams(next, { replace: true });
  };

  const updateCategoryFilters = (values: string[]) => {
    setCategoryFilters(normalizeFacetSelection(categoryFilters, values));
    setCurrentPage(1);
  };

  const updateApiFormatFilters = (values: string[]) => {
    setApiFormatFilters(normalizeFacetSelection(apiFormatFilters, values));
    setCurrentPage(1);
  };

  const updateCapabilityFilters = (values: string[]) => {
    setCapabilityFilters(normalizeFacetSelection(capabilityFilters, values));
    setCurrentPage(1);
  };

  const resetFilters = () => {
    setSearch("");
    setProviderFilterState(new Set());
    setCategoryFilters(new Set());
    setApiFormatFilters(new Set());
    setCapabilityFilters(new Set());
    setIncludeUnsetContextWindow(true);
    setContextWindowRange([0, unlimitedContextWindow]);
    setCurrentPage(1);
    const next = new URLSearchParams(searchParams);
    next.delete("provider");
    setSearchParams(next, { replace: true });
  };

  const hasActiveFilters = Boolean(
    search.trim() ||
    providerFilters.size ||
    categoryFilters.size ||
    apiFormatFilters.size ||
    capabilityFilters.size ||
    !includeUnsetContextWindow ||
    contextWindowRange[0] > 0 ||
    contextWindowRange[1] !== unlimitedContextWindow,
  );

  const filteredModels = useMemo(() => {
    const term = search.trim().toLocaleLowerCase();
    return models.filter((model) => {
      const provider = providersById.get(model.providerId);
      const contextWindow = model.config.contextWindow;
      return (
        (providerFilters.size === 0 || providerFilters.has(model.providerId)) &&
        (categoryFilters.size === 0 || categoryFilters.has(model.category)) &&
        (apiFormatFilters.size === 0 || (provider && apiFormatFilters.has(provider.apiFormat))) &&
        [...capabilityFilters].every((capability) => model.config.capabilities[capability]) &&
        (contextWindow === null
          ? includeUnsetContextWindow
          : contextWindow >= contextWindowRange[0] && contextWindow <= contextWindowRange[1]) &&
        (!term ||
        model.modelId.toLocaleLowerCase().includes(term) ||
        model.displayName.toLocaleLowerCase().includes(term) ||
          model.providerName.toLocaleLowerCase().includes(term))
      );
    });
  }, [
    apiFormatFilters,
    capabilityFilters,
    categoryFilters,
    contextWindowRange,
    includeUnsetContextWindow,
    models,
    providerFilters,
    providersById,
    search,
  ]);
  const modelPage = useMemo(
    () => pageItems(filteredModels, currentPage),
    [currentPage, filteredModels],
  );

  useEffect(() => {
    if (currentPage !== modelPage.currentPage) {
      setCurrentPage(modelPage.currentPage);
    }
  }, [currentPage, modelPage.currentPage]);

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

  const fetchModels = async (provider: AiProvider) => {
    if (fetchingProviderIds.has(provider.id)) return;
    setFetchingProviderIds((current) => new Set(current).add(provider.id));
    setNotice(null);
    try {
      const result = await commandData(commands.fetchAiProviderModels({ providerId: provider.id }));
      setCatalog({ provider, models: result.models, truncated: result.truncated });
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setFetchingProviderIds((current) => {
        const next = new Set(current);
        next.delete(provider.id);
        return next;
      });
    }
  };

  const addRemoteModel = async (providerId: string, modelId: string): Promise<AiModel> => {
    const created = await commandData(commands.createAiModel({
      providerId,
      modelId,
      displayName: modelId,
      icon: null,
      category: "text",
      isDefault: false,
      config: createDefaultModelConfig(),
    }));
    await invalidateModels();
    return created;
  };

  const removeRemoteModel = async (modelId: string) => {
    await commandData(commands.deleteAiModel({ modelId }));
    await invalidateModels();
  };

  const testModel = async (model: AiModel) => {
    if (testingModelIds.has(model.id)) return;
    setTestingModelIds((current) => new Set(current).add(model.id));
    setNotice(null);
    try {
      const result = await commandData(commands.testAiModel({ modelId: model.id }));
      setTestResult(result);
    } catch (error) {
      setNotice(errorMessage(error));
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
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button className="el-button settings-action settings-action--primary" type="button" disabled={providers.length === 0} title={providers.length ? undefined : "请先添加模型供应商"}>
              <Plus size={15} aria-hidden="true" />新增模型<ChevronDown size={14} aria-hidden="true" />
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" sideOffset={6} collisionPadding={8}>
            {providers.map((provider) => (
              <DropdownMenuItem key={provider.id} onSelect={() => void fetchModels(provider)}>
                <Download size={14} aria-hidden="true" />
                <AiIconName icon={provider.icon} kind="provider">从 {provider.name} 获取</AiIconName>
              </DropdownMenuItem>
            ))}
            <DropdownMenuItem onSelect={() => setEditor({ kind: "new", providerId: providers[0]?.id ?? "", modelId: "" })}>
              <Pencil size={14} aria-hidden="true" />手动添加模型
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </header>

      {notice && (
        <div className="settings-notice-row" role="alert">
          <p className="settings-notice settings-notice--error" key={notice}>{notice}</p>
          <Button
            className="settings-action settings-action--quiet"
            size="small"
            onClick={() => setNotice(null)}
          >
            关闭
          </Button>
        </div>
      )}

      <div className="model-pool-layout">
        <aside className="model-pool-filters" aria-label="模型筛选">
          <div className="model-pool-filters__heading">
            <div>
              <h3>筛选模型</h3>
              <span>{filteredModels.length} / {models.length}</span>
            </div>
            <Button
              className="settings-action settings-action--quiet model-filter-reset"
              disabled={!hasActiveFilters}
              size="small"
              onClick={resetFilters}
            >
              <RotateCcw size={13} aria-hidden="true" />
              重置
            </Button>
          </div>

          <label className="search-field model-pool-search">
            <Search size={15} aria-hidden="true" />
            <input
              aria-label="搜索模型"
              placeholder="搜索模型或供应商"
              value={search}
              onChange={(event) => {
                setSearch(event.target.value);
                setCurrentPage(1);
              }}
            />
          </label>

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
                  icon={<AiEntityIcon icon={provider.icon} kind="provider" size={16} />}
                />
              ))}
            </ToggleGroup>
          </FacetFilterSection>

          <FacetFilterSection title="模型分类">
            <ToggleGroup
              aria-label="按模型分类筛选"
              className="model-filter-pills"
              type="multiple"
              value={facetGroupValue(categoryFilters)}
              onValueChange={updateCategoryFilters}
            >
              <FilterPill value="all" label="全部分类" count={models.length} />
              {categories.map((category) => {
                const CategoryIcon = categoryIcons[category];
                return (
                  <FilterPill
                    key={category}
                    value={category}
                    label={categoryLabels[category]}
                    count={countModels(models, (model) => model.category === category)}
                    icon={<CategoryIcon size={14} aria-hidden="true" />}
                  />
                );
              })}
            </ToggleGroup>
          </FacetFilterSection>

          <FacetFilterSection title="API 格式">
            <ToggleGroup
              aria-label="按 API 格式筛选"
              className="model-filter-pills"
              type="multiple"
              value={facetGroupValue(apiFormatFilters)}
              onValueChange={updateApiFormatFilters}
            >
              <FilterPill value="all" label="全部格式" count={models.length} />
              {providerApiFormatOptions.map((option) => (
                <FilterPill
                  key={option.value}
                  value={option.value}
                  label={shortApiFormatLabel(option.value)}
                  count={countModels(
                    models,
                    (model) => providersById.get(model.providerId)?.apiFormat === option.value,
                  )}
                />
              ))}
            </ToggleGroup>
          </FacetFilterSection>

          <FacetFilterSection title="支持的能力">
            <ToggleGroup
              aria-label="按模型能力筛选"
              className="model-filter-pills"
              type="multiple"
              value={facetGroupValue(capabilityFilters)}
              onValueChange={updateCapabilityFilters}
            >
              <FilterPill value="all" label="全部能力" count={models.length} />
              {capabilityOptions.map((option) => {
                const CapabilityIcon = option.icon;
                return (
                  <FilterPill
                    key={option.value}
                    value={option.value}
                    label={option.label}
                    count={countModels(models, (model) => model.config.capabilities[option.value])}
                    icon={<CapabilityIcon size={14} aria-hidden="true" />}
                  />
                );
              })}
            </ToggleGroup>
          </FacetFilterSection>

          <FacetFilterSection title="上下文窗口">
            <div className="context-window-filter">
              <div className="context-window-filter__value">
                <span>范围</span>
                <output>{formatContextRange(contextWindowRange)}</output>
              </div>
              <Slider
                aria-label="上下文窗口范围"
                disabled={maxConfiguredContextWindow === 0}
                min={0}
                max={contextWindowSliderMax}
                step={contextWindowStep}
                value={contextWindowSliderValue}
                onValueChange={(values) => {
                  const minimum = values[0] ?? 0;
                  const maximum = values[1] ?? contextWindowSliderMax;
                  setContextWindowRange([
                    minimum,
                    maximum >= contextWindowSliderMax ? unlimitedContextWindow : maximum,
                  ]);
                  setCurrentPage(1);
                }}
              />
              <div className="context-window-filter__scale" aria-hidden="true">
                <span>0</span>
                <span>{formatContextWindow(contextWindowSliderMax)}</span>
              </div>
              <ToggleGroup
                aria-label="未设置上下文窗口筛选"
                className="model-filter-pills model-filter-pills--context"
                type="multiple"
                value={includeUnsetContextWindow ? ["unset"] : []}
                onValueChange={(values) => {
                  setIncludeUnsetContextWindow(values.includes("unset"));
                  setCurrentPage(1);
                }}
              >
                <FilterPill
                  value="unset"
                  label="未设置"
                  count={countModels(models, (model) => model.config.contextWindow === null)}
                />
              </ToggleGroup>
            </div>
          </FacetFilterSection>
        </aside>

        <div className="model-pool-results">
          <div className="model-pool-results__toolbar">
            <div>
              <strong>{filteredModels.length}</strong>
              <span> 个模型</span>
            </div>
            <ToggleGroup
              aria-label="模型展示方式"
              className="model-view-toggle"
              type="single"
              value={viewMode}
              onValueChange={(value) => value && setViewMode(value as ModelViewMode)}
            >
              <ToggleGroupItem value="grid" aria-label="网格视图" title="网格视图">
                <LayoutGrid size={15} aria-hidden="true" />
              </ToggleGroupItem>
              <ToggleGroupItem value="table" aria-label="表格视图" title="表格视图">
                <List size={15} aria-hidden="true" />
              </ToggleGroupItem>
            </ToggleGroup>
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
            <div className="settings-state model-pool-results__empty">
              <span>没有符合当前筛选条件的模型。</span>
              <Button className="settings-action settings-action--quiet" size="small" onClick={resetFilters}>
                <RotateCcw size={13} aria-hidden="true" />重置筛选
              </Button>
            </div>
          ) : (
            <>
              <DndContext
                sensors={sensors}
                modifiers={viewMode === "table" ? verticalDragModifiers : []}
                collisionDetection={samePurposeCollisionDetection}
                onDragEnd={handleSortEnd}
              >
                {viewMode === "grid" ? (
                  <SortableContext items={modelPage.items.map((model) => model.id)} strategy={rectSortingStrategy}>
                    <div className="model-card-grid">
                      {modelPage.items.map((model) => (
                        <SortableModelCard
                          key={model.id}
                          model={model}
                          apiFormat={providersById.get(model.providerId)?.apiFormat}
                          disabled={busy || testingModelIds.has(model.id)}
                          testing={testingModelIds.has(model.id)}
                          onTest={() => void testModel(model)}
                          onMakeDefault={() => void makeDefault(model)}
                          onEdit={() => setEditor({ kind: "edit", model })}
                          onDelete={() => setDeleteModel(model)}
                        />
                      ))}
                    </div>
                  </SortableContext>
                ) : (
                  <div className="settings-table-wrap">
                    <table className="settings-table settings-table--models">
                      <colgroup>
                        <col className="model-table-column model-table-column--order" />
                        <col className="model-table-column model-table-column--name" />
                        <col className="model-table-column model-table-column--category" />
                        <col className="model-table-column model-table-column--capabilities" />
                        <col className="model-table-column model-table-column--provider" />
                        <col className="model-table-column model-table-column--context" />
                        <col className="model-table-column model-table-column--actions" />
                      </colgroup>
                      <thead>
                        <tr>
                          <th className="model-sort-column">序号</th>
                          <th>模型</th>
                          <th>分类 / 场景</th>
                          <th>支持能力</th>
                          <th>供应商 / API</th>
                          <th>上下文</th>
                          <th className="settings-table__actions-column">操作</th>
                        </tr>
                      </thead>
                      <SortableContext items={modelPage.items.map((model) => model.id)} strategy={verticalListSortingStrategy}>
                        <tbody>
                          {modelPage.items.map((model) => (
                            <SortableModelRow
                              key={model.id}
                              model={model}
                              apiFormat={providersById.get(model.providerId)?.apiFormat}
                              disabled={busy || testingModelIds.has(model.id)}
                              testing={testingModelIds.has(model.id)}
                              onTest={() => void testModel(model)}
                              onMakeDefault={() => void makeDefault(model)}
                              onEdit={() => setEditor({ kind: "edit", model })}
                              onDelete={() => setDeleteModel(model)}
                            />
                          ))}
                        </tbody>
                      </SortableContext>
                    </table>
                  </div>
                )}
              </DndContext>
              <AiSettingsPagination
                ariaLabel="模型池分页"
                currentPage={modelPage.currentPage}
                total={filteredModels.length}
                onCurrentPageChange={setCurrentPage}
              />
            </>
          )}
        </div>
      </div>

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

      {catalog && (
        <RemoteModelDialog
          catalog={catalog}
          configuredModels={models}
          onOpenChange={(open) => !open && setCatalog(null)}
          onAdd={addRemoteModel}
          onRemove={removeRemoteModel}
        />
      )}

      <TestResultDialog result={testResult} models={models} onOpenChange={(open) => !open && setTestResult(null)} />

      <AlertDialog.Root open={deleteModel !== null} onOpenChange={(open) => !open && setDeleteModel(null)}>
          <AlertDialog.Portal>
            <AlertDialog.Overlay className="dialog-overlay" />
            <AlertDialog.Content className="dialog-content dialog-content--small">
              <AlertDialog.Title>删除模型配置</AlertDialog.Title>
            <AlertDialog.Description>
              将从模型池删除
              {deleteModel && (
                <AiIconName icon={deleteModel.icon ?? deleteModel.providerIcon} kind="model">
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
  disabled: boolean;
  testing: boolean;
  onTest: () => void;
  onMakeDefault: () => void;
  onEdit: () => void;
  onDelete: () => void;
};

function FacetFilterSection({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="model-filter-section">
      <h3>{title}</h3>
      {children}
    </section>
  );
}

function FilterPill({
  value,
  label,
  count,
  icon,
}: {
  value: string;
  label: string;
  count: number;
  icon?: ReactNode;
}) {
  return (
    <ToggleGroupItem className="model-filter-pill" value={value}>
      {icon && <span className="model-filter-pill__icon">{icon}</span>}
      <span className="model-filter-pill__label">{label}</span>
      <span className="model-filter-pill__count">{count}</span>
    </ToggleGroupItem>
  );
}

function SortableModelCard({
  model,
  apiFormat,
  disabled,
  testing,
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

  const CategoryIcon = categoryIcons[model.category];

  return (
    <article
      ref={setNodeRef}
      style={style}
      className={`model-card${isDragging ? " model-card--dragging" : ""}`}
      aria-label={model.displayName}
    >
      <header className="model-card__header">
        <div className="model-card__identity">
          <span className="model-card__icon" aria-hidden="true">
            <AiEntityIcon icon={model.icon ?? model.providerIcon} kind="model" size={24} />
          </span>
          <div>
            <h3 title={model.displayName}>{model.displayName}</h3>
            <code title={model.modelId}>{model.modelId}</code>
          </div>
        </div>
        <button
          ref={setActivatorNodeRef}
          className="model-card__sort-handle"
          type="button"
          disabled={disabled}
          aria-label={`拖拽调整 ${model.displayName} 排序，当前第 ${model.sortOrder + 1} 位`}
          title="按住并拖动卡片排序"
          {...attributes}
          {...listeners}
        >
          <GripVertical size={15} aria-hidden="true" />
          <span>{model.sortOrder + 1}</span>
        </button>
      </header>

      <div className="model-card__badges">
        <span className="settings-status" data-model-category={model.category}>
          <CategoryIcon size={12} aria-hidden="true" />
          {categoryLabels[model.category]}
        </span>
        {model.isDefault && (
          <span className="settings-status settings-status--default">
            <Star size={11} aria-hidden="true" />
            {purposeLabels[model.purpose]}默认
          </span>
        )}
      </div>

      <dl className="model-card__details">
        <div>
          <dt>供应商</dt>
          <dd><AiIconName icon={model.providerIcon} kind="provider">{model.providerName}</AiIconName></dd>
        </div>
        <div>
          <dt>API</dt>
          <dd title={apiFormat ? providerApiFormatLabel(apiFormat) : undefined}>
            {apiFormat ? shortApiFormatLabel(apiFormat) : "未知"}
          </dd>
        </div>
        <div>
          <dt>上下文</dt>
          <dd>{formatContextWindow(model.config.contextWindow)}</dd>
        </div>
      </dl>

      <div className="model-card__capabilities">
        <span>支持能力</span>
        <ModelCapabilityList capabilities={model.config.capabilities} />
      </div>

      <footer className="model-card__footer">
        <ModelActionGroup
          model={model}
          disabled={disabled}
          testing={testing}
          onTest={onTest}
          onMakeDefault={onMakeDefault}
          onEdit={onEdit}
          onDelete={onDelete}
        />
      </footer>
    </article>
  );
}

function SortableModelRow({
  model,
  apiFormat,
  disabled,
  testing,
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
  const CategoryIcon = categoryIcons[model.category];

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
      <td className="model-name-cell"><strong><AiIconName icon={model.icon ?? model.providerIcon} kind="model">{model.displayName}</AiIconName></strong><small title={model.modelId}>{model.modelId}</small></td>
      <td>
        <div className="model-badges">
          <span className="settings-status" data-model-category={model.category}>
            <CategoryIcon size={12} aria-hidden="true" />
            {categoryLabels[model.category]}
          </span>
          {model.isDefault && (
            <span className="settings-status settings-status--default">
              <Star size={11} aria-hidden="true" />{purposeLabels[model.purpose]}默认
            </span>
          )}
        </div>
      </td>
      <td><ModelCapabilityList capabilities={model.config.capabilities} /></td>
      <td>
        <div className="model-provider-cell">
          <AiIconName icon={model.providerIcon} kind="provider">{model.providerName}</AiIconName>
          <small title={apiFormat ? providerApiFormatLabel(apiFormat) : undefined}>
            {apiFormat ? shortApiFormatLabel(apiFormat) : "未知格式"}
          </small>
        </div>
      </td>
      <td><span className="model-context-window">{formatContextWindow(model.config.contextWindow)}</span></td>
      <td className="settings-table__actions-column">
        <ModelActionGroup
          model={model}
          disabled={disabled}
          testing={testing}
          onTest={onTest}
          onMakeDefault={onMakeDefault}
          onEdit={onEdit}
          onDelete={onDelete}
        />
      </td>
    </tr>
  );
}

function ModelCapabilityList({ capabilities }: { capabilities: AiModelCapabilities }) {
  const supported = capabilityOptions.filter((option) => capabilities[option.value]);
  if (supported.length === 0) {
    return <span className="model-capabilities__empty">未标注</span>;
  }
  return (
    <div className="model-capabilities" aria-label="支持的模型能力">
      {supported.map((option) => {
        const CapabilityIcon = option.icon;
        return (
          <span data-model-capability={option.value} key={option.value} title={option.label}>
            <CapabilityIcon size={12} aria-hidden="true" />
            {option.label}
          </span>
        );
      })}
    </div>
  );
}

function ModelActionGroup({
  model,
  disabled,
  testing,
  onTest,
  onMakeDefault,
  onEdit,
  onDelete,
}: Omit<ModelItemProps, "apiFormat">) {
  return (
    <div className="row-actions model-actions" role="group" aria-label={`${model.displayName} 操作`}>
      {categorySupportsModelTest(model.category) && (
        <Button
          aria-label={testing ? `正在测试 ${model.displayName}` : `测试 ${model.displayName}`}
          className="settings-action settings-action--test settings-action--icon"
          disabled={disabled}
          size="small"
          title={testing ? "测试中…" : "测试"}
          onClick={onTest}
        >
          {testing ? <LoaderCircle className="is-spinning" size={14} /> : <Zap size={14} />}
        </Button>
      )}
      <Button
        aria-label={model.isDefault ? `${model.displayName} 是当前默认模型` : `将 ${model.displayName} 设为默认模型`}
        className={`settings-action settings-action--quiet settings-action--icon${model.isDefault ? " settings-action--favorite-active" : ""}`}
        disabled={disabled || model.isDefault}
        size="small"
        title={model.isDefault ? "当前默认模型" : "设为默认"}
        onClick={onMakeDefault}
      >
        <Star
          aria-hidden="true"
          className={model.isDefault ? "model-action__favorite-icon is-active" : "model-action__favorite-icon"}
          size={14}
        />
      </Button>
      <Button
        aria-label={`编辑 ${model.displayName}`}
        className="settings-action settings-action--edit settings-action--icon"
        disabled={disabled}
        size="small"
        title="编辑"
        onClick={onEdit}
      >
        <Pencil size={14} />
      </Button>
      <Button
        aria-label={`删除 ${model.displayName}`}
        className="settings-action settings-action--delete settings-action--icon"
        disabled={disabled}
        size="small"
        title="删除"
        onClick={onDelete}
      >
        <Trash2 size={14} />
      </Button>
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

function normalizeFacetSelection<T extends string>(
  current: ReadonlySet<T>,
  values: readonly string[],
): Set<T> {
  const selected = values.filter((value) => value !== "all") as T[];
  if (values.includes("all") && current.size > 0) return new Set();
  return new Set(selected);
}

function facetGroupValue<T extends string>(selected: ReadonlySet<T>): string[] {
  return selected.size === 0 ? ["all"] : [...selected];
}

function countModels(models: readonly AiModel[], predicate: (model: AiModel) => boolean): number {
  return models.reduce((count, model) => count + (predicate(model) ? 1 : 0), 0);
}

function contextSliderStep(maximum: number): number {
  if (maximum <= 32_768) return 1_024;
  if (maximum <= 262_144) return 8_192;
  if (maximum <= 2_097_152) return 65_536;
  return 262_144;
}

function formatContextWindow(value: number | null): string {
  if (value === null) return "未设置";
  if (value >= 1_000_000) return `${new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 1 }).format(value / 1_000_000)}M`;
  if (value >= 1_000) return `${new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 0 }).format(value / 1_000)}K`;
  return `${value}`;
}

function formatContextRange([minimum, maximum]: [number, number]): string {
  if (minimum === 0 && maximum === unlimitedContextWindow) return "不限";
  if (maximum === unlimitedContextWindow) return `≥ ${formatContextWindow(minimum)}`;
  if (minimum === 0) return `≤ ${formatContextWindow(maximum)}`;
  return `${formatContextWindow(minimum)} – ${formatContextWindow(maximum)}`;
}

function shortApiFormatLabel(format: AiApiFormat): string {
  if (format === "chatCompletions") return "Chat Completions";
  if (format === "responses") return "Responses";
  return "Anthropic";
}

function ModelDialog({ editor, providers, onClose, onSave }: { editor: EditorState; providers: AiProvider[]; onClose: () => void; onSave: (value: { providerId: string; modelId: string; displayName: string; icon: AiIcon | null; category: AiModelCategory; isDefault: boolean; config: AiModelConfig }) => Promise<void> }) {
  const existing = editor.kind === "edit" ? editor.model : null;
  const initialConfig = existing?.config ?? createDefaultModelConfig();
  const initialProviderId = editor.kind === "edit" ? editor.model.providerId : editor.providerId;
  const initialModelId = editor.kind === "edit" ? editor.model.modelId : editor.modelId;
  const initialContextWindow = contextWindowInput(initialConfig.contextWindow);
  const [providerId, setProviderId] = useState(initialProviderId || providers[0]?.id || "");
  const [modelId, setModelId] = useState(initialModelId);
  const [displayName, setDisplayName] = useState(existing?.displayName ?? initialModelId);
  const [icon, setIcon] = useState<AiIcon | null>(existing?.icon ?? null);
  const [category, setCategory] = useState<AiModelCategory>(existing?.category ?? "text");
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
  const [error, setError] = useState<string | null>(null);
  const isTextLike = category === "text" || category === "multimodal";
  const extraBodyPreview = useMemo(
    () => createExtraBodyJsonPreview(extraBodyParameters),
    [extraBodyParameters],
  );

  const selectedProvider = providers.find((provider) => provider.id === providerId);
  const selectedProtocol = selectedProvider?.apiFormat;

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
    setError(null);
    try {
      if (!providerId || !modelId.trim() || !displayName.trim()) throw new Error("请填写供应商、模型 ID 和显示名称");
      const baseConfig = createDefaultModelConfig();
      const parameters = isTextLike ? extraBodyDraftsToParameters(extraBodyParameters) : [];
      const parsedContextWindow = isTextLike ? parseContextWindow(contextWindow, contextWindowUnit) : null;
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
      await onSave({ providerId, modelId: modelId.trim(), displayName: displayName.trim(), icon, category, isDefault, config });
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
              <Dialog.Close
                aria-label="关闭"
                className="settings-dialog-close"
                title="关闭"
              >
                <X size={16} aria-hidden="true" />
              </Dialog.Close>
            </div>
            <section className="model-form-section">
              <h3>基础信息</h3>
              <div className="settings-form-grid">
                <div className="field-label"><span>供应商</span>
                  <Select value={providerId} onValueChange={setProviderId}>
                    <SelectTrigger className="w-full"><SelectValue /></SelectTrigger>
                    <SelectContent>
                      {providers.map((provider) => <SelectItem key={provider.id} value={provider.id}><AiIconName icon={provider.icon} kind="provider">{provider.name}</AiIconName></SelectItem>)}
                    </SelectContent>
                  </Select>
                </div>
                <div className="field-label"><span>模型分类</span>
                  <Select value={category} onValueChange={(value) => setCategory(value as AiModelCategory)}>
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
                      if (!displayName) setDisplayName(nextValue);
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
                <AiIconField label="模型图标" value={icon} onChange={setIcon} />
                <label className="checkbox-field settings-form-grid__wide"><input type="checkbox" checked={isDefault} onChange={(event) => setIsDefault(event.target.checked)} /><span>设为“{purposeLabels[categoryPurpose(category)]}”场景默认模型</span></label>
              </div>
            </section>

            {category === "embedding" && <section className="model-form-section"><h3>向量配置</h3><label className="field-label">支持的维度列表<input className="settings-field-control" placeholder="例如：768, 1024, 1536" value={dimensions} onChange={(event) => setDimensions(event.target.value)} /><small>正整数，以逗号分隔；保存时排序并去重，最多 64 项。</small></label></section>}

            {isTextLike && (
              <>
                <section className="model-form-section">
                  <h3>模型能力</h3>
                  <div className="checkbox-grid">
                    <label className="checkbox-field"><input type="checkbox" checked={supportsVision} disabled={category !== "multimodal"} onChange={(event) => setSupportsVision(event.target.checked)} /><span>支持视觉理解</span></label>
                    <label className="checkbox-field"><input type="checkbox" checked={supportsStructuredOutput} onChange={(event) => setSupportsStructuredOutput(event.target.checked)} /><span>结构化输出</span></label>
                    <label className="checkbox-field"><input type="checkbox" checked={supportsFunctionCalling} onChange={(event) => setSupportsFunctionCalling(event.target.checked)} /><span>Function Calling</span></label>
                  </div>
                </section>
                <section className="model-form-section">
                  <h3>标准生成参数</h3>
                  <p>这些字段用于生成基础请求；同名 extra_body 参数会在发送前覆盖它们。</p>
                  <div className="settings-form-grid settings-form-grid--numbers">
                    <ContextWindowField value={contextWindow} unit={contextWindowUnit} onChange={setContextWindow} onUnitChange={setContextWindowUnit} />
                    <NumberField label="最大输出 Token" value={maxTokens} onChange={setMaxTokens} min="1" max="1000000" placeholder="供应商默认" hint="范围 1–1,000,000" />
                    <NumberField label="温度" value={temperature} onChange={setTemperature} min="0" max="2" step="0.1" placeholder="默认 1" hint="范围 0–2" />
                    <NumberField label="top_p" value={topP} onChange={setTopP} min="0" max="1" step="0.05" placeholder="默认 1" hint="范围 0–1" />
                    <NumberField label="频率惩罚" value={frequencyPenalty} onChange={setFrequencyPenalty} min="-2" max="2" step="0.1" placeholder="默认 0" hint="范围 -2–2" />
                    <NumberField label="存在惩罚" value={presencePenalty} onChange={setPresencePenalty} min="-2" max="2" step="0.1" placeholder="默认 0" hint="范围 -2–2" />
                  </div>
                </section>
                <section className="model-form-section model-form-section--extra-body">
                  <div className="extra-body-parameters-heading">
                    <div>
                      <h3>extra_body 参数</h3>
                      <p>当前协议：{selectedProtocol === "responses" ? "Responses" : selectedProtocol === "anthropicMessages" ? "Anthropic Messages" : "Chat Completions"}。支持类型化 Object/Array 与最多 4 层嵌套，配置值会直接加入请求并覆盖同名标准字段。</p>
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
                </section>
              </>
            )}
            <AlertDialog.Root open={isTextLike && pendingPaste !== null} onOpenChange={(open) => {
              if (!open) setExtraBodyEditor((current) => ({ ...current, pendingPaste: null }));
            }}>
              <AlertDialog.Portal>
                <AlertDialog.Overlay className="dialog-overlay" />
                <AlertDialog.Content className="dialog-content dialog-content--small" onCloseAutoFocus={(event) => {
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
              {error && <p className="form-error model-dialog__error" role="alert" aria-live="polite">{error}</p>}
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

function NumberField({ label, value, onChange, min, max, step, placeholder, hint }: { label: string; value: string; onChange: (value: string) => void; min?: string; max?: string; step?: string; placeholder?: string; hint?: string }) {
  const optionalInputProps = {
    ...(min !== undefined ? { min } : {}),
    ...(max !== undefined ? { max } : {}),
    ...(step !== undefined ? { step } : {}),
    ...(placeholder !== undefined ? { placeholder } : {}),
  };

  return <label className="field-label">{label}<input className="settings-field-control" type="number" {...optionalInputProps} value={value} onChange={(event) => onChange(event.target.value)} />{hint && <small>{hint}；留空使用供应商默认值。</small>}</label>;
}

function ContextWindowField({ value, unit, onChange, onUnitChange }: { value: string; unit: ContextWindowUnit; onChange: (value: string) => void; onUnitChange: (value: ContextWindowUnit) => void }) {
  return (
    <div className="field-label">
      <span>上下文窗口</span>
      <div className="number-with-unit">
        <input className="settings-field-control" min="0.001" step="any" placeholder="例如 128" type="number" value={value} onChange={(event) => onChange(event.target.value)} />
        <Select value={unit} onValueChange={(nextUnit) => onUnitChange(nextUnit as ContextWindowUnit)}>
          <SelectTrigger aria-label="上下文窗口单位"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="k">K · 千</SelectItem>
            <SelectItem value="m">M · 百万</SelectItem>
          </SelectContent>
        </Select>
      </div>
      <small>K = 1,000，M = 1,000,000。留空时，Chat 和 Agent 默认使用 {DEFAULT_CHAT_CONTEXT_WINDOW.toLocaleString("zh-CN")} token。</small>
    </div>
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
                : "Chat Completions",
            evidence: result.evidence === "reasoning" ? "推理增量" : "文本增量",
          }
    : null;
  return (
    <Dialog.Root open={result !== null} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>模型测试成功</Dialog.Title>
              <Dialog.Description>{resultCopy?.description}</Dialog.Description>
            </div>
            <Dialog.Close
              aria-label="关闭"
              className="settings-dialog-close"
              title="关闭"
            >
              <X size={16} aria-hidden="true" />
            </Dialog.Close>
          </div>
          <div className="test-result">
            <Check size={22} aria-hidden="true" />
            <dl>
              <div><dt>模型</dt><dd><AiIconName icon={testedModel?.icon ?? testedModel?.providerIcon} kind="model">{testedModel?.displayName ?? result?.modelId}</AiIconName></dd></div>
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
        className="extra-body-tree__action"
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
        <div className="extra-body-tree__name">{nameControl}{descriptionControl}</div>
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
