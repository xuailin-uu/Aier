import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Check, Cloud, Files, Hammer, Laptop, LayoutTemplate, MessageSquareQuote, Search } from "lucide-react";
import { Checkbox } from "radix-ui";

import {
  ElementButton as Button,
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from "../../components/ui";
import { commands, type McpPluginSummary } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import {
  filterMcpPlugins,
  mcpPickerQueryKey, mcpSelectionBlockReason, type McpPickerCategory,
} from "./mcp-picker-model";
import "./mcp-picker.css";

async function installedPlugins(signal: AbortSignal): Promise<McpPluginSummary[]> {
  const plugins = new Map<string, McpPluginSummary>();
  // The installed-service repository has a hard limit of 512 entries.
  for (let page = 1; page <= 11; page += 1) {
    signal.throwIfAborted();
    const result = await commandData(commands.listMcpPlugins({
      query: null, filter: "enabled", page, pageSize: 50,
    }));
    signal.throwIfAborted();
    for (const plugin of result.items) plugins.set(plugin.id, plugin);
    if (plugins.size > 512) throw new Error("已安装服务数量超过上限");
    if (result.currentPage >= result.totalPages) return [...plugins.values()];
  }
  throw new Error("服务列表发生变化，请重试");
}

type McpPickerProps = {
  listId: string;
  selectedIds: readonly string[];
  disabled: boolean;
  agentMode: boolean;
  onSelectionChange: (ids: string[]) => void;
  onEnableAgent: () => void;
  onClose: () => void;
};

export function McpPicker({
  listId, selectedIds, disabled, agentMode, onSelectionChange, onEnableAgent, onClose,
}: McpPickerProps) {
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<McpPickerCategory>("all");
  const searchRef = useRef<HTMLInputElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const pendingFocusRef = useRef<string | null>(null);
  const libraryQuery = useQuery({
    queryKey: mcpPickerQueryKey,
    queryFn: ({ signal }) => installedPlugins(signal),
    staleTime: 0,
    gcTime: 60_000,
  });
  const plugins = libraryQuery.data ?? [];
  const visible = useMemo(
    () => filterMcpPlugins(libraryQuery.data ?? [], query, category),
    [libraryQuery.data, query, category],
  );
  const virtualizer = useVirtualizer({
    count: visible.length,
    getScrollElement: () => scrollRef.current,
    getItemKey: (index) => visible[index]?.id ?? index,
    estimateSize: () => 72,
    overscan: 4,
  });

  useEffect(() => {
    searchRef.current?.focus();
  }, []);
  useEffect(() => {
    virtualizer.scrollToOffset(0);
  }, [query, category, virtualizer]);
  useEffect(() => {
    if (!libraryQuery.data) return;
    const available = new Set(libraryQuery.data.filter((plugin) => plugin.enabled).map((plugin) => plugin.id));
    const next = selectedIds.filter((id) => available.has(id));
    if (next.length !== selectedIds.length) onSelectionChange(next);
  }, [libraryQuery.data, selectedIds, onSelectionChange]);

  const focusRow = (index: number, direction: 1 | -1 = 1) => {
    if (disabled) return;
    for (let current = index; current >= 0 && current < visible.length; current += direction) {
      const plugin = visible[current];
      if (!plugin || mcpSelectionBlockReason(plugin, selectedIds, plugins)) continue;
      const id = `${listId}-${plugin.id}-selected`;
      pendingFocusRef.current = id;
      virtualizer.scrollToIndex(current, { align: "auto" });
      document.getElementById(id)?.focus();
      return;
    }
    if (direction === -1) searchRef.current?.focus();
  };

  const focusMountedControl = (node: HTMLButtonElement | null) => {
    if (node && pendingFocusRef.current === node.id && !node.disabled) {
      node.focus();
      pendingFocusRef.current = null;
    }
  };

  return (
    <section className="mcp-picker" aria-label="选择 MCP 服务">
      <header className="mcp-picker__header">
        <label className="search-field model-pool-search mcp-picker__search">
          <Search aria-hidden="true" size={15} />
          <input ref={searchRef} type="search" aria-label="搜索已启用的 MCP 服务"
            placeholder="搜索已启用的 MCP 服务…" maxLength={256} value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "ArrowDown" && !event.nativeEvent.isComposing) {
                event.preventDefault();
                focusRow(0);
              }
            }} />
        </label>
        <Select value={category} onValueChange={(value) => {
          if (value === "all" || value === "local" || value === "remote") setCategory(value);
        }}>
          <SelectTrigger aria-label="按部署类型分类" size="sm"><SelectValue /></SelectTrigger>
          <SelectContent className="mcp-picker-category">
            <SelectItem value="all">全部分类</SelectItem>
            <SelectItem value="local">本地服务</SelectItem>
            <SelectItem value="remote">远程服务</SelectItem>
          </SelectContent>
        </Select>
      </header>
      {libraryQuery.isPending ? (
        <div className="mcp-picker__status" role="status">正在加载已启用服务…</div>
      ) : libraryQuery.isError ? (
        <div className="mcp-picker__status" role="alert">
          <span>{errorMessage(libraryQuery.error)}</span>
          <Button onClick={() => void libraryQuery.refetch()}>重试</Button>
        </div>
      ) : visible.length === 0 ? (
        <div className="mcp-picker__status">
          {plugins.length === 0 ? "暂无已启用的 MCP 服务，请到设置中管理。" : "没有匹配的服务"}
        </div>
      ) : (
        <div ref={scrollRef} className="mcp-picker__list" id={listId} role="group" aria-label="已启用的 MCP 服务">
          <div className="mcp-picker__space" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((row) => {
              const plugin = visible[row.index];
              if (!plugin) return null;
              const checked = selectedIds.includes(plugin.id);
              const blockReason = mcpSelectionBlockReason(plugin, selectedIds, plugins);
              const remote = plugin.installKind === "remote";
              const LocationIcon = remote ? Cloud : Laptop;
              const connectionStatus = plugin.testStatus === "failed" ? "连接异常"
                : plugin.testStatus === "authRequired" ? "需要授权" : null;
              const description = [connectionStatus, blockReason ?? plugin.description].filter(Boolean).join(" · ");
              // The market's Skill collection is its tools list, so count it once.
              const capabilities = [
                { label: "工具 / Skill", count: plugin.toolCount, icon: Hammer },
                { label: "提示词", count: plugin.promptCount, icon: MessageSquareQuote },
                { label: "上下文资源", count: plugin.resourceCount, icon: Files },
                { label: "资源模板", count: plugin.resourceTemplateCount, icon: LayoutTemplate },
              ].filter(({ count }) => count > 0);
              return (
                <div key={plugin.id} className="mcp-picker__row" data-selected={checked || undefined}
                  style={{ height: row.size, transform: `translateY(${row.start}px)` }}
                  onKeyDown={(event) => {
                    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                      event.preventDefault();
                      const next = row.index + (event.key === "ArrowDown" ? 1 : -1);
                      if (next < 0) searchRef.current?.focus();
                      else focusRow(next, event.key === "ArrowDown" ? 1 : -1);
                    }
                  }}>
                  <Checkbox.Root className="mcp-picker__checkbox" checked={checked}
                    id={`${listId}-${plugin.id}-selected`} ref={focusMountedControl}
                    disabled={disabled || Boolean(blockReason)}
                    aria-label={`选择 ${plugin.name}`} title={blockReason ?? `选择 ${plugin.name}`}
                    onCheckedChange={(next) => onSelectionChange(next === true
                      ? [...selectedIds, plugin.id] : selectedIds.filter((id) => id !== plugin.id))}>
                    <Checkbox.Indicator><Check aria-hidden="true" size={13} /></Checkbox.Indicator>
                  </Checkbox.Root>
                  <div className="mcp-picker__identity" title={plugin.description}>
                    <div className="mcp-picker__name-row">
                      <strong title={plugin.name}>{plugin.name}</strong>
                      <span className="mcp-picker__features">
                        {capabilities.map(({ label, count, icon: CapabilityIcon }) => (
                          <span key={label} className="mcp-picker__capability" title={`${label}：${count}`} aria-label={`${label}：${count}`}>
                            <CapabilityIcon size={13} aria-hidden="true" />{count}
                          </span>
                        ))}
                      </span>
                      <span className="mcp-picker__location" data-location={remote ? "remote" : "local"}>
                        <LocationIcon size={13} aria-hidden="true" />
                        {remote ? "远程" : "本地"}
                      </span>
                    </div>
                    <small title={description}>{description}</small>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      )}
      <footer className="mcp-picker__footer">
        <span aria-live="polite">已选 {selectedIds.length} 个服务</span>
        <Button disabled={disabled || selectedIds.length === 0} onClick={() => onSelectionChange([])}>清空</Button>
        {!agentMode && <Button disabled={disabled} onClick={onEnableAgent}>切换到 Agent</Button>}
        <Button onClick={onClose}>完成</Button>
      </footer>
    </section>
  );
}
