import { useVirtualizer } from "@tanstack/react-virtual";
import { Check, Plus } from "lucide-react";
import { useRef, useState } from "react";
import { useSettingsOperation } from "../../lib/settings-operation";

import { SearchField } from "../../components/ui/SearchField";
import {
  type AiIcon,
  type FetchAiModelsResponse,
  type ProbeAiProviderRequest,
} from "../../lib/ipc/bindings";
import { AiEntityIcon } from "./AiEntityIcon";
import { providerPresets, type ProviderPreset } from "./provider-presets";

export function ProviderPlatforms({
  active,
  icon,
  disabled,
  onChange,
}: {
  active: ProviderPreset;
  icon: AiIcon | null;
  disabled: boolean;
  onChange: (preset: ProviderPreset) => void;
}) {
  return (
    <fieldset className="provider-platforms" disabled={disabled}>
      <legend>模型平台</legend>
      {[providerPresets.slice(0, 4), providerPresets.slice(4, 8), providerPresets.slice(8)].map((row, index) => (
        <div key={index}>
          {row.map((preset) => {
            const selected = preset === active;
            const symbol = selected ? icon : preset.icon;
            return (
              <label key={preset.name}>
                <input type="radio" name="platform" checked={selected} onChange={() => onChange(preset)} />
                {symbol ? <AiEntityIcon icon={symbol} kind="provider" size={18} /> : <Plus size={16} />}
                {preset.name}
                {selected && <Check size={14} />}
              </label>
            );
          })}
        </div>
      ))}
    </fieldset>
  );
}

export function useProviderProbe() {
  const attached = useRef(false);
  const [catalog, setCatalog] = useState<FetchAiModelsResponse | null>(null);
  const [selected, setSelected] = useState(new Set<string>());
  const [error, setError] = useState("");
  const probe = useSettingsOperation("/settings/ai/providers", ["providerProbe"], ({ result, error }) => {
    if (!attached.current) return;
    attached.current = false;
    if (result?.kind === "providerProbe") {
      setCatalog(result.value);
      const ids = new Set(result.value.models.map(item => item.id));
      setSelected(previous => new Set([...previous].filter(item => ids.has(item))));
    } else {
      setCatalog(null);
      setSelected(new Set());
      setError(error?.message ?? "");
    }
  });
  const pending = probe.pending;
  function clear() {
    attached.current = false;
    setError("");
    setCatalog(null);
    setSelected(new Set());
  }
  async function test(request: ProbeAiProviderRequest) {
    if (pending) return;
    attached.current = true;
    setError("");
    await probe.start({ kind: "providerProbe", request });
  }

  return { pending, catalog, selected, setSelected, test, error, clear };
}

export function ProviderCatalog({
  probe,
  icon,
  disabled,
}: {
  probe: ReturnType<typeof useProviderProbe>;
  icon: AiIcon | null;
  disabled: boolean;
}) {
  const [search, setSearch] = useState("");
  const [scroll, setScroll] = useState<HTMLElement | null>(null);
  const { catalog, selected, setSelected } = probe;
  const term = search.trim().toLowerCase();
  const filtered = (catalog?.models ?? []).filter(
    (m) => m.id.toLowerCase().includes(term) || m.name?.toLowerCase().includes(term),
  );
  const matches = filtered.filter((m) => selected.has(m.id)).length;
  const virtualizer = useVirtualizer({
    count: filtered.length,
    getScrollElement: () => scroll,
    estimateSize: () => 56,
    overscan: 8,
  });
  function toggle(ids: string[], checked: boolean) {
    setSelected((prev) => {
      const next = new Set(prev);
      for (const id of ids) {
        if (checked) next.add(id);
        else next.delete(id);
      }
      return next;
    });
  }

  return (
    <aside className="provider-catalog" aria-label="模型列表">
      <div>
        <strong>模型列表</strong>
        <small>共 {catalog?.models.length} 个</small>
      </div>
      <SearchField
        type="search"
        aria-label="搜索远端模型"
        placeholder="搜索模型名称或 ID"
        value={search}
        onKeyDown={(event) => {
          if (event.key === "Enter") event.preventDefault();
        }}
        onValueChange={value => {
          setSearch(value);
          scroll?.scrollTo(0, 0);
        }}
      />
      <div>
        <label>
          <input
            type="checkbox"
            disabled={disabled || !filtered.length}
            checked={!!matches && matches === filtered.length}
            ref={(node) => {
              if (node) node.indeterminate = matches > 0 && matches < filtered.length;
            }}
            onChange={(event) =>
              toggle(
                filtered.map((m) => m.id),
                event.target.checked,
              )
            }
          />
          {term ? "全选搜索结果" : "全选"}
        </label>
        <small>
          已选 {selected.size} / {catalog?.models.length}
        </small>
      </div>
      {catalog?.truncated && <small role="alert">目录已截断，仅展示部分模型。</small>}
      <section className="provider-catalog__scroll" ref={setScroll}>
        {!filtered.length && <p>{term ? "没有匹配的模型" : "供应商未返回可用模型"}</p>}
        <div className="remote-model-list__canvas" style={{ height: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((item) => {
            const model = filtered[item.index];
            if (!model) return null;
            return (
              <label
                key={model.id}
                className="provider-catalog__row"
                style={{ transform: `translateY(${item.start}px)` }}
              >
                <AiEntityIcon icon={null} kind="model" modelId={model.id} providerIcon={icon} size={20} />
                <span title={model.id}>
                  {model.name || model.id}
                  {model.name && model.name !== model.id && <small>{model.id}</small>}
                </span>
                <input
                  type="checkbox"
                  disabled={disabled}
                  checked={selected.has(model.id)}
                  onChange={(event) => toggle([model.id], event.target.checked)}
                />
              </label>
            );
          })}
        </div>
      </section>
      <small>默认添加为多模态模型，上下文为 1M，可在模型池调整。</small>
    </aside>
  );
}
