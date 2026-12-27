import { useMemo, useState, type ReactNode } from "react";
import { Braces, Eye, RotateCcw, SlidersHorizontal, Wrench, type LucideIcon } from "lucide-react";
import {
  ElementButton as Button, Popover, PopoverContent, PopoverTrigger, Slider, ToggleGroup, ToggleGroupItem,
} from "../../components/ui";
import type { AiApiFormat, AiModel, AiModelCapabilities, AiModelCategory, AiProvider } from "../../lib/ipc/bindings";
import { providerApiFormatOptions } from "./provider-form";

type CapabilityFilter = keyof AiModelCapabilities;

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

type ModelCriteria = {
  search: string;
  providerFilters: ReadonlySet<string>;
  categoryFilters: ReadonlySet<AiModelCategory>;
  apiFormatFilters: ReadonlySet<AiApiFormat>;
  capabilityFilters: ReadonlySet<CapabilityFilter>;
  contextWindowRange: readonly [number, number];
  includeUnsetContextWindow: boolean;
};

export function filterModels(
  models: readonly AiModel[],
  providersById: ReadonlyMap<string, Pick<AiProvider, "apiFormat">>,
  { search, providerFilters, categoryFilters, apiFormatFilters, capabilityFilters, contextWindowRange,
    includeUnsetContextWindow }: ModelCriteria,
) {
  const term = search.trim().toLocaleLowerCase();
  const capabilities = [...capabilityFilters];
  return models.filter((model) => {
    const provider = providersById.get(model.providerId);
    const contextWindow = model.config.contextWindow;
    return (
      (providerFilters.size === 0 || providerFilters.has(model.providerId)) &&
      (categoryFilters.size === 0 || categoryFilters.has(model.category)) &&
      (apiFormatFilters.size === 0 || (provider && apiFormatFilters.has(provider.apiFormat))) &&
      capabilities.every((capability) => model.config.capabilities[capability]) &&
      (contextWindow === null
        ? includeUnsetContextWindow
        : contextWindow >= contextWindowRange[0] && contextWindow <= contextWindowRange[1]) &&
      (!term ||
        model.modelId.toLocaleLowerCase().includes(term) ||
        model.displayName.toLocaleLowerCase().includes(term) ||
        model.providerName.toLocaleLowerCase().includes(term))
    );
  });
}

// The pool stores provider selections in the URL. A tier picker keeps them local until it closes.
export type ModelFilterPosition = {
  categories: AiModelCategory[];
  formats: AiApiFormat[];
  capabilities: CapabilityFilter[];
  includeUnset: boolean;
  range: [number, number];
};

export function useModelFilters(
  models: readonly AiModel[],
  providers: readonly AiProvider[],
  providerFilters: ReadonlySet<string>,
  onChange: () => void,
  resetProviders: () => void,
  initial?: ModelFilterPosition,
) {
  const [categoryFilters, setCategoryFilters] = useState<Set<AiModelCategory>>(() => new Set(initial?.categories));
  const [apiFormatFilters, setApiFormatFilters] = useState<Set<AiApiFormat>>(() => new Set(initial?.formats));
  const [capabilityFilters, setCapabilityFilters] = useState<Set<CapabilityFilter>>(() => new Set(initial?.capabilities));
  const [includeUnsetContextWindow, setIncludeUnsetContextWindow] = useState(initial?.includeUnset ?? true);
  const [contextWindowRange, setContextWindowRange] = useState<[number, number]>(initial?.range ?? [0, unlimitedContextWindow]);
  const [search, setSearch] = useState("");
  const changeSearch = (value: string) => {
    setSearch(value);
    onChange();
  };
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

  const updateCategoryFilters = (values: string[]) => {
    setCategoryFilters(normalizeFacetSelection(categoryFilters, values));
    onChange();
  };

  const updateApiFormatFilters = (values: string[]) => {
    setApiFormatFilters(normalizeFacetSelection(apiFormatFilters, values));
    onChange();
  };

  const updateCapabilityFilters = (values: string[]) => {
    setCapabilityFilters(normalizeFacetSelection(capabilityFilters, values));
    onChange();
  };

  const resetFilters = () => {
    setSearch("");
    resetProviders();
    setCategoryFilters(new Set());
    setApiFormatFilters(new Set());
    setCapabilityFilters(new Set());
    setIncludeUnsetContextWindow(true);
    setContextWindowRange([0, unlimitedContextWindow]);
    onChange();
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

  const filteredModels = useMemo(() => filterModels(models, providersById, {
    search, providerFilters, categoryFilters, apiFormatFilters, capabilityFilters, contextWindowRange, includeUnsetContextWindow,
  }), [models, providersById, search, providerFilters, categoryFilters, apiFormatFilters, capabilityFilters,
    contextWindowRange, includeUnsetContextWindow]);
  return {
    models, providersById, search, changeSearch, filteredModels, hasActiveFilters, resetFilters,
    categoryFilters, updateCategoryFilters, apiFormatFilters, updateApiFormatFilters,
    capabilityFilters, updateCapabilityFilters, includeUnsetContextWindow, setIncludeUnsetContextWindow,
    contextWindowRange, setContextWindowRange, maxConfiguredContextWindow, contextWindowStep,
    contextWindowSliderMax, contextWindowSliderValue, onChange,
  };
}

export function ModelFilterPopover({ filters, children, apiReady = true, returnToSearch }: {
  returnToSearch?: () => void;
  apiReady?: boolean;
  filters: ReturnType<typeof useModelFilters>;
  children?: ReactNode;
}) {
  const {
    models, providersById, filteredModels, hasActiveFilters, resetFilters,
    apiFormatFilters, updateApiFormatFilters, capabilityFilters, updateCapabilityFilters,
    includeUnsetContextWindow, setIncludeUnsetContextWindow, contextWindowRange, setContextWindowRange,
    maxConfiguredContextWindow, contextWindowStep, contextWindowSliderMax, contextWindowSliderValue, onChange,
  } = filters;
  return (
    <Popover>
      <PopoverTrigger className="settings-icon" aria-label="筛选模型" data-filtered={hasActiveFilters}>
        <SlidersHorizontal size={17} />
      </PopoverTrigger>
      <PopoverContent
        align="end"
        className="model-pool-filters settings-filter-panel"
        aria-label="模型筛选"
        onCloseAutoFocus={event => {
          if (returnToSearch) {
            event.preventDefault();
            returnToSearch();
          }
        }}
      >
        <div className="model-pool-filters__heading">
          <div>
            <h3>筛选模型</h3>
            <span>
              {filteredModels.length} / {models.length}
            </span>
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

        {children}

        <FacetFilterSection title="API 格式">
          <ToggleGroup
            aria-label="按 API 格式筛选"
            disabled={!apiReady}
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
                onChange();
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
                onChange();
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
      </PopoverContent>
    </Popover>
  );
}

export function FacetFilterSection({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="model-filter-section">
      <h3>{title}</h3>
      {children}
    </section>
  );
}

export function FilterPill({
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

export function ModelCapabilityList({ capabilities }: { capabilities: AiModelCapabilities }) {
  const supported = capabilityOptions.filter((option) => capabilities[option.value]);
  if (supported.length === 0) {
    return null;
  }
  return (
    <div className="model-capabilities" aria-label="支持的模型能力">
      {supported.map((option) => {
        const CapabilityIcon = option.icon;
        return (
          <span data-model-capability={option.value} key={option.value} title={option.label}>
            <CapabilityIcon size={12} aria-hidden="true" />
            <span className="sr-only">{option.label}</span>
          </span>
        );
      })}
    </div>
  );
}

export function normalizeFacetSelection<T extends string>(current: ReadonlySet<T>, values: readonly string[]): Set<T> {
  const selected = values.filter((value) => value !== "all") as T[];
  if (values.includes("all") && current.size > 0) return new Set();
  return new Set(selected);
}

export function facetGroupValue<T extends string>(selected: ReadonlySet<T>): string[] {
  return selected.size === 0 ? ["all"] : [...selected];
}

export function countModels(models: readonly AiModel[], predicate: (model: AiModel) => boolean): number {
  return models.reduce((count, model) => count + (predicate(model) ? 1 : 0), 0);
}

function contextSliderStep(maximum: number): number {
  if (maximum <= 32_768) return 1_024;
  if (maximum <= 262_144) return 8_192;
  if (maximum <= 2_097_152) return 65_536;
  return 262_144;
}

export function formatContextWindow(value: number | null): string {
  if (value === null) return "未设置";
  if (value >= 1_000_000)
    return `${new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 1 }).format(value / 1_000_000)}M`;
  if (value >= 1_000)
    return `${new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 0 }).format(value / 1_000)}K`;
  return `${value}`;
}

function formatContextRange([minimum, maximum]: [number, number]): string {
  if (minimum === 0 && maximum === unlimitedContextWindow) return "不限";
  if (maximum === unlimitedContextWindow) return `≥ ${formatContextWindow(minimum)}`;
  if (minimum === 0) return `≤ ${formatContextWindow(maximum)}`;
  return `${formatContextWindow(minimum)} – ${formatContextWindow(maximum)}`;
}

export function shortApiFormatLabel(format: AiApiFormat): string {
  if (format === "chatCompletions") return "Chat Completions";
  if (format === "responses") return "Responses";
  if (format === "gemini") return "Gemini";
  return "Anthropic";
}
