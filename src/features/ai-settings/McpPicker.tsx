import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Check, LoaderCircle, Search } from "lucide-react";
import { Checkbox } from "radix-ui";
import { toast } from "sonner";

import {
  ElementButton as Button,
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch,
} from "../../components/ui";
import { commands, type McpPluginSummary } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import {
  filterMcpPlugins, maxSelectedMcpPlugins, maxSelectedMcpTools,
  mcpPickerQueryKey, mcpSelectionBlockReason, type McpPickerCategory,
} from "./mcp-picker-model";
import "./mcp-picker.css";

async function installedPlugins(signal: AbortSignal): Promise<McpPluginSummary[]> {
  const plugins = new Map<string, McpPluginSummary>();
  // The installed-service repository has a hard limit of 512 entries.
  for (let page = 1; page <= 11; page += 1) {
    signal.throwIfAborted();
    const result = await commandData(commands.listMcpPlugins({
      query: null, filter: "all", page, pageSize: 50,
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
  const queryClient = useQueryClient();
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<McpPickerCategory>("all");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [ownerId] = useState(() => `mcp-picker-${crypto.randomUUID()}`);
  const busyRef = useRef(false);
  const mountedRef = useRef(true);
  const searchRef = useRef<HTMLInputElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const selectionRef = useRef(selectedIds);
  const pendingFocusRef = useRef<string | null>(null);
  selectionRef.current = selectedIds;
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
    mountedRef.current = true;
    searchRef.current?.focus();
    return () => {
      mountedRef.current = false;
      void commands.cancelMcpPluginOperation(ownerId);
    };
  }, [ownerId]);
  useEffect(() => {
    virtualizer.scrollToOffset(0);
  }, [query, category, virtualizer]);
  useEffect(() => {
    if (!libraryQuery.data) return;
    const available = new Set(libraryQuery.data.filter((plugin) => plugin.enabled).map((plugin) => plugin.id));
    const next = selectedIds.filter((id) => available.has(id));
    if (next.length !== selectedIds.length) onSelectionChange(next);
  }, [libraryQuery.data, selectedIds, onSelectionChange]);

  const focusRow = (index: number) => {
    const plugin = visible[index];
    if (!plugin) return;
    const selectionDisabled = disabled || busyId !== null
      || Boolean(mcpSelectionBlockReason(plugin, selectedIds, plugins));
    const id = `${listId}-${plugin.id}-${selectionDisabled ? "enabled" : "selected"}`;
    pendingFocusRef.current = id;
    virtualizer.scrollToIndex(index, { align: "auto" });
    document.getElementById(id)?.focus();
  };

  const focusMountedControl = (node: HTMLButtonElement | null) => {
    if (node && pendingFocusRef.current === node.id && !node.disabled) {
      node.focus();
      pendingFocusRef.current = null;
    }
  };

  const toggleEnabled = async (plugin: McpPluginSummary, enabled: boolean) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusyId(plugin.id);
    try {
      const result = await commandData(commands.setMcpPluginEnabled({
        ownerId, pluginId: plugin.id, enabled,
      }));
      if (mountedRef.current && !result.enabled) {
        onSelectionChange(selectionRef.current.filter((id) => id !== plugin.id));
      }
      await queryClient.invalidateQueries({ queryKey: ["mcp-plugins"] });
      if (enabled && !result.enabled) {
        toast.warning("MCP 服务未能启用", {
          description: result.lastErrorMessage ?? "连接测试未通过，请到插件设置检查配置。",
        });
      }
    } catch (error) {
      if (mountedRef.current) toast.error("MCP 状态更新失败", { description: errorMessage(error) });
    } finally {
      busyRef.current = false;
      if (mountedRef.current) setBusyId(null);
    }
  };

  return (
    <section className="mcp-picker" aria-label="选择 MCP 服务">
      <header className="mcp-picker__header">
        <label className="mcp-picker__search">
          <Search aria-hidden="true" size={15} />
          <input ref={searchRef} type="search" aria-label="搜索已安装的 MCP 服务"
            placeholder="搜索已安装的服务…" maxLength={256} value={query}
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
          <SelectContent>
            <SelectItem value="all">全部分类</SelectItem>
            <SelectItem value="local">本地服务</SelectItem>
            <SelectItem value="remote">远程服务</SelectItem>
          </SelectContent>
        </Select>
      </header>
      <p className="mcp-picker__hint">勾选供当前会话的 Agent 使用；开关控制服务全局启停。</p>
      {libraryQuery.isPending ? (
        <div className="mcp-picker__status" role="status">正在加载已安装服务…</div>
      ) : libraryQuery.isError ? (
        <div className="mcp-picker__status" role="alert">
          <span>{errorMessage(libraryQuery.error)}</span>
          <Button onClick={() => void libraryQuery.refetch()}>重试</Button>
        </div>
      ) : visible.length === 0 ? (
        <div className="mcp-picker__status">
          {plugins.length === 0 ? "尚未安装 MCP 服务，请先到设置 → AI → MCP 市场安装。" : "没有匹配的服务"}
        </div>
      ) : (
        <div ref={scrollRef} className="mcp-picker__list" id={listId} role="group" aria-label="已安装的 MCP 服务">
          <div className="mcp-picker__space" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((row) => {
              const plugin = visible[row.index];
              if (!plugin) return null;
              const checked = selectedIds.includes(plugin.id);
              const blockReason = mcpSelectionBlockReason(plugin, selectedIds, plugins);
              return (
                <div key={plugin.id} className="mcp-picker__row" data-selected={checked || undefined}
                  style={{ height: row.size, transform: `translateY(${row.start}px)` }}
                  onKeyDown={(event) => {
                    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                      event.preventDefault();
                      const next = row.index + (event.key === "ArrowDown" ? 1 : -1);
                      if (next < 0) searchRef.current?.focus();
                      else focusRow(Math.min(next, visible.length - 1));
                    }
                  }}>
                  <Checkbox.Root className="mcp-picker__checkbox" checked={checked}
                    id={`${listId}-${plugin.id}-selected`} ref={focusMountedControl}
                    disabled={disabled || busyId !== null || Boolean(blockReason)}
                    aria-label={`选择 ${plugin.name}`} title={blockReason ?? `选择 ${plugin.name}`}
                    onCheckedChange={(next) => onSelectionChange(next === true
                      ? [...selectedIds, plugin.id] : selectedIds.filter((id) => id !== plugin.id))}>
                    <Checkbox.Indicator><Check aria-hidden="true" size={13} /></Checkbox.Indicator>
                  </Checkbox.Root>
                  <div className="mcp-picker__identity" title={plugin.description}>
                    <strong>{plugin.name}</strong>
                    <span>{plugin.toolCount} 个工具 · {plugin.installKind === "remote" ? "远程" : "本地"}
                      {plugin.testStatus === "failed" ? " · 连接异常" : plugin.testStatus === "authRequired" ? " · 需要授权" : ""}</span>
                    <small>{blockReason ?? plugin.description}</small>
                  </div>
                  <div className="mcp-picker__enabled">
                    {busyId === plugin.id ? <LoaderCircle className="mcp-picker__spinner" aria-label="正在更新" size={14} />
                      : <span>{plugin.enabled ? "已启用" : "已关闭"}</span>}
                    <Switch aria-label={`${plugin.enabled ? "关闭" : "启用"} ${plugin.name}`}
                      id={`${listId}-${plugin.id}-enabled`} ref={focusMountedControl}
                      checked={plugin.enabled} disabled={busyId !== null}
                      onCheckedChange={(enabled) => void toggleEnabled(plugin, enabled)} />
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      )}
      <footer className="mcp-picker__footer">
        <span aria-live="polite">已选 {selectedIds.length}/{maxSelectedMcpPlugins} · 最多 {maxSelectedMcpTools} 个工具</span>
        <Button disabled={disabled || selectedIds.length === 0} onClick={() => onSelectionChange([])}>清空</Button>
        {!agentMode && <Button className="mcp-picker__primary" disabled={disabled} onClick={onEnableAgent}>切换到 Agent</Button>}
        <Button className={agentMode ? "mcp-picker__primary" : ""} onClick={onClose}>完成</Button>
      </footer>
    </section>
  );
}
