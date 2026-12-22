import { useMemo, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { LoaderCircle, Plus, Search, Trash2, X } from "lucide-react";
import { Dialog } from "radix-ui";

import {
  ElementButton as Button,
} from "../../components/ui";
import type { AiModel, AiProvider, RemoteAiModel } from "../../lib/ipc/bindings";
import { AiIconName } from "./AiEntityIcon";
import { remoteModelLabel } from "./model-config";
import { errorMessage } from "./ipc";

export function RemoteModelDialog({
  catalog,
  configuredModels,
  onOpenChange,
  onAdd,
  onRemove,
  onGoToPool,
}: {
  catalog: {
    provider: AiProvider;
    apiKeyId?: string | null;
    apiKeyLabel?: string | null;
    models: RemoteAiModel[];
    truncated: boolean;
  };
  configuredModels: readonly AiModel[];
  onOpenChange: (open: boolean) => void;
  onAdd: (providerId: string, modelId: string, apiKeyId?: string | null) => Promise<AiModel>;
  onRemove: (modelId: string) => Promise<void>;
  onGoToPool?: () => void;
}) {
  const [search, setSearch] = useState("");
  const [scrollElement, setScrollElement] = useState<HTMLDivElement | null>(null);
  const [pendingModelId, setPendingModelId] = useState<string | null>(null);
  const [optimisticAdded, setOptimisticAdded] = useState<Map<string, AiModel>>(() => new Map());
  const [optimisticRemoved, setOptimisticRemoved] = useState<Set<string>>(() => new Set());
  const [actionError, setActionError] = useState<string | null>(null);
  const configuredByRemoteId = useMemo(() => {
    const result = new Map(
      configuredModels
        .filter((model) => model.providerId === catalog.provider.id)
        .map((model) => [model.modelId, model] as const),
    );
    for (const [modelId, model] of optimisticAdded) result.set(modelId, model);
    for (const modelId of optimisticRemoved) result.delete(modelId);
    return result;
  }, [catalog.provider.id, configuredModels, optimisticAdded, optimisticRemoved]);
  const filtered = catalog.models.filter((model) =>
    model.id.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()),
  );
  const virtualizer = useVirtualizer({
    count: filtered.length,
    getScrollElement: () => scrollElement,
    estimateSize: () => 42,
    overscan: 8,
  });

  const addModel = async (modelId: string) => {
    if (pendingModelId || configuredByRemoteId.has(modelId)) return;
    setPendingModelId(modelId);
    setActionError(null);
    try {
      const created = await onAdd(catalog.provider.id, modelId, catalog.apiKeyId ?? null);
      setOptimisticRemoved((current) => {
        const next = new Set(current);
        next.delete(modelId);
        return next;
      });
      setOptimisticAdded((current) => new Map(current).set(modelId, created));
    } catch (error) {
      setActionError(errorMessage(error));
    } finally {
      setPendingModelId(null);
    }
  };

  const removeModel = async (model: AiModel) => {
    if (pendingModelId) return;
    setPendingModelId(model.modelId);
    setActionError(null);
    try {
      await onRemove(model.id);
      setOptimisticAdded((current) => {
        const next = new Map(current);
        next.delete(model.modelId);
        return next;
      });
      setOptimisticRemoved((current) => new Set(current).add(model.modelId));
    } catch (error) {
      setActionError(errorMessage(error));
    } finally {
      setPendingModelId(null);
    }
  };

  return (
    <Dialog.Root open onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content remote-model-dialog">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>
                <AiIconName icon={catalog.provider.icon} kind="provider">
                  {catalog.provider.name} 的远端模型
                </AiIconName>
              </Dialog.Title>
              <Dialog.Description>
                {catalog.provider.oauthService === "openrouter" ? "已按 OpenRouter 账号偏好和策略筛选。" : ""}
                {catalog.apiKeyLabel ? `当前使用 API Key：${catalog.apiKeyLabel}。添加的模型将自动绑定到该 Key。` : ""}
                共 {catalog.models.length} 个模型，仅在本窗口临时展示。
                {catalog.truncated ? " 结果已按上限截断。" : ""}
                添加时先按文本模型进入模型池，可在模型池继续配置与测试。
              </Dialog.Description>
            </div>
            <Dialog.Close
              aria-label="关闭"
              className="settings-dialog-close"
              title="关闭"
            >
              <X size={16} aria-hidden="true" />
            </Dialog.Close>
          </div>
          <label className="search-field">
            <Search size={15} aria-hidden="true" />
            <input aria-label="搜索远端模型" placeholder="搜索模型 ID" value={search} onChange={(event) => setSearch(event.target.value)} />
          </label>
          {actionError && (
            <div className="settings-notice-row remote-model-dialog__notice" role="alert">
              <p className="settings-notice settings-notice--error" key={actionError}>{actionError}</p>
              <button type="button" className="settings-icon" aria-label="关闭提示" onClick={() => setActionError(null)}>
                <X size={16} aria-hidden="true" />
              </button>
            </div>
          )}
          <div className="remote-model-list" ref={setScrollElement}>
            {filtered.length === 0 ? (
              <div className="settings-state">没有匹配的远端模型。</div>
            ) : (
              <div className="remote-model-list__canvas" style={{ height: virtualizer.getTotalSize() }}>
                {virtualizer.getVirtualItems().map((item) => {
                  const remote = filtered[item.index];
                  if (!remote) return null;
                  const configured = configuredByRemoteId.get(remote.id);
                  const isPending = pendingModelId === remote.id;
                  return (
                    <div className="remote-model-row" key={remote.id} style={{ transform: `translateY(${item.start}px)` }}>
                      <AiIconName icon={configured?.icon ?? catalog.provider.icon} kind="model">
                        <code title={remote.id}>{remoteModelLabel(remote.id, catalog.provider.modelPrefix)}</code>
                      </AiIconName>
                      {configured && (catalog.provider.apiKeys?.length ?? 0) > 1 && configured.apiKeyLabel && (
                        <span className="settings-entry__status" title={`当前绑定：${configured.apiKeyLabel}`}>
                          {configured.apiKeyLabel}
                        </span>
                      )}
                      {configured ? (
                        <Button
                          className="settings-action settings-action--delete remote-model-row__added"
                          disabled={pendingModelId !== null}
                          size="small"
                          onClick={() => void removeModel(configured)}
                        >
                          {isPending ? <LoaderCircle className="is-spinning" size={14} /> : <Trash2 size={14} />}
                          {isPending ? "移除中" : "已添加 · 点击移除"}
                        </Button>
                      ) : (
                        <Button
                          className="settings-action settings-action--quiet"
                          disabled={pendingModelId !== null}
                          size="small"
                          onClick={() => void addModel(remote.id)}
                        >
                          {isPending ? <LoaderCircle className="is-spinning" size={14} /> : <Plus size={14} />}
                          {isPending ? "添加中" : "添加模型"}
                        </Button>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
          {onGoToPool && (
            <div className="dialog-actions">
              <Button className="settings-action settings-action--primary" onClick={onGoToPool}>
                前往模型池
              </Button>
            </div>
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
