import { useMemo, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { Check, ChevronDown, RotateCcw, Sparkles } from "lucide-react";

import { PageControls } from "../../components/ui/PageControls";
import {
  ModelSelector, ModelSelectorContent, ModelSelectorInput, ModelSelectorItem, ModelSelectorList,
  ModelSelectorName, ModelSelectorTrigger,
} from "../../components/ai-elements";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import { commands, type AiModel } from "../../lib/ipc/bindings";
import { AiEntityIcon } from "./AiEntityIcon";
import { AI_SETTINGS_PAGE_SIZE, pageItems } from "./ai-settings-pagination";
import { commandData } from "./ipc";
import { categoryLabels } from "./model-config";
import { formatContextWindow, ModelCapabilityList, ModelFilterPopover, shortApiFormatLabel, useModelFilters } from "./ModelFilters";
import { aiProviderQueryKey } from "./queries";
import "./agent-model-selector.css";

type ModelOptions = {
  models: readonly AiModel[];
  value: string | null;
  allowInherit?: boolean;
  clearLabel?: string;
  composer?: boolean;
  disabled: boolean;
  onSelect: (value: string | null) => void;
};

export function AgentModelSelector({ title, open, onOpenChange, triggerTitle, ...options }: ModelOptions & {
  title: string;
  triggerTitle?: string | undefined;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const selected = options.models.find(model => model.id === options.value);
  const { composer, disabled, allowInherit = true, clearLabel = "沿用主模型" } = options;
  const name = selected?.displayName || selected?.modelId;
  const label = selected ? (composer ? name : name + " · " + selected.providerName)
    : composer ? "选择" + title
    : options.value ? "已失效的配置"
    : allowInherit ? clearLabel
    : options.models.length ? "请重新选择模型" : "请先在设置中添加对话模型";
  return (
    <ModelSelector open={open} onOpenChange={onOpenChange}>
      <ModelSelectorTrigger className={composer ? undefined : "agent-model-trigger"}
        aria-label={composer ? "选择" + title + (name ? "，当前 " + name : "") : title}
        title={triggerTitle ?? label} disabled={disabled}>
        {selected ? (
          <AiEntityIcon icon={selected.icon} kind="model" modelId={selected.modelId}
            providerIcon={selected.providerIcon} size={composer ? 15 : 18} />
        ) : composer && <Sparkles size={15} aria-hidden="true" />}
        <span className={composer ? "ai-chat-model__name" : undefined}>{label}</span>
        <ChevronDown size={composer ? 14 : 16} aria-hidden="true" />
      </ModelSelectorTrigger>
      <ModelSelectorContent title={"选择" + title} className="agent-model-picker" shouldFilter={false} initialModelId={options.value}>
        <AgentModelOptions {...options} title={title} close={() => onOpenChange(false)} onSelect={id => {
          if (!composer && id === options.value) onOpenChange(false);
          else options.onSelect(id);
        }} />
      </ModelSelectorContent>
    </ModelSelector>
  );
}

// Mount only in the open dialog. Filters never change the model pool URL or another tier.
function AgentModelOptions({
  models, value, disabled, onSelect, allowInherit = true, clearLabel = "沿用主模型", composer, title, close,
}: ModelOptions & { title: string; close: () => void }) {
  const input = useRef<HTMLInputElement>(null);
  const providers = useQuery({
    queryKey: aiProviderQueryKey, retry: false,
    queryFn: () => commandData(commands.listAiProviders()),
  });
  const names = useMemo(() => new Map(models.map(model => [model.providerId, model.providerName])), [models]);
  const [provider, setProvider] = useState("all");
  const [page, setPage] = useState(() =>
    1 + Math.floor(Math.max(0, models.findIndex(model => model.id === value)) / AI_SETTINGS_PAGE_SIZE));
  const selectedProviders = useMemo(() => new Set(provider === "all" ? [] : [provider]), [provider]);
  const filters = useModelFilters(models, providers.data ?? [], selectedProviders, () => setPage(1), () => setProvider("all"));
  const { search, changeSearch, categoryFilters, updateCategoryFilters, filteredModels, providersById } = filters;
  const { items, currentPage, pageCount } = pageItems(filteredModels, page);

  return (
    <>
      <ModelSelectorInput ref={input} placeholder="搜索模型名称、ID 或供应商" value={search} onValueChange={changeSearch} />
      {/* The command list must not handle Enter and arrow keys from the nested filter controls. */}
      <div className="agent-model-picker__filters" onKeyDown={event => event.stopPropagation()}>
        <Select value={provider} onValueChange={id => { setProvider(id); setPage(1); }}>
          <SelectTrigger size="sm" aria-label="按供应商筛选"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="all">全部供应商</SelectItem>
            {[...names].map(([id, name]) => <SelectItem key={id} value={id}>{name}</SelectItem>)}
          </SelectContent>
        </Select>
        <Select value={[...categoryFilters][0] ?? "all"} onValueChange={id => updateCategoryFilters([id])}>
          <SelectTrigger size="sm" aria-label="按模型类型筛选"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="all">全部类型</SelectItem>
            {[...new Set(models.map(model => model.category))].map(type =>
              <SelectItem key={type} value={type}>{categoryLabels[type]}</SelectItem>)}
          </SelectContent>
        </Select>
        <ModelFilterPopover filters={filters} apiReady={providers.isSuccess} returnToSearch={() => input.current?.focus()} />
        <button className="settings-icon" type="button" aria-label="重置筛选" title="重置筛选"
          disabled={!filters.hasActiveFilters} onClick={filters.resetFilters}>
          <RotateCcw size={15} />
        </button>
      </div>
      {providers.isError && <div className="agent-model-picker__notice" role="status">
        供应商协议读取失败，暂时无法按 API 格式筛选。
        <button type="button" onClick={() => void providers.refetch()}>重试</button>
      </div>}
      <ModelSelectorList key={currentPage} aria-label={"可用" + title}>
        {!items.length && <div className="ai-element-model-selector__empty" role="status">
          {models.length ? "没有符合当前筛选条件的模型。" : composer
            ? <Link to="/settings/ai/models" onClick={close}>没有可用的{title}，前往模型池配置</Link>
            : "模型池暂无可用模型。"}
        </div>}
        {items.map(model => {
          const format = providersById.get(model.providerId)?.apiFormat;
          const name = model.displayName || model.modelId;
          const details = [model.providerName, categoryLabels[model.category], format && shortApiFormatLabel(format),
            model.config.contextWindow && formatContextWindow(model.config.contextWindow)].filter(Boolean).join(" · ");
          return (
            <ModelSelectorItem key={model.id} value={model.id} disabled={disabled} onSelect={() => onSelect(model.id)}>
              <AiEntityIcon icon={model.icon} kind="model" modelId={model.modelId} providerIcon={model.providerIcon} />
              <ModelSelectorName>
                <span title={name}>{name}{name !== model.modelId && <small> · {model.modelId}</small>}</span>
                <small title={details}>{details}</small>
              </ModelSelectorName>
              <ModelCapabilityList capabilities={model.config.capabilities} />
              <span className="ai-element-model-selector__selection">
                {model.id === value && <Check size={16} aria-label="已选择" />}
              </span>
            </ModelSelectorItem>
          );
        })}
      </ModelSelectorList>
      <div className="agent-model-picker__footer" onKeyDown={event => event.stopPropagation()}>
        {allowInherit && <button type="button" disabled={disabled} aria-pressed={value === null} onClick={() => onSelect(null)}>
          {clearLabel}{value === null && <Check size={15} aria-hidden="true" />}
        </button>}
        <span role="status">{filteredModels.length} 个模型{pageCount > 1 && " · " + currentPage + " / " + pageCount}</span>
        {pageCount > 1 && (
          <PageControls
            previous={{ disabled: currentPage === 1, onClick: () => setPage(currentPage - 1) }}
            next={{ disabled: currentPage === pageCount, onClick: () => setPage(currentPage + 1) }}
          />
        )}
      </div>
    </>
  );
}
