import { useSettingsOperation } from "../../lib/settings-operation";
import { useQueryClient } from "@tanstack/react-query";
import { runWorkspaceOperation, useSettingsPath, useSettingsResidency } from "../../lib/workspace-resources";
import { useEffect, useEffectEvent, useMemo, useRef, useState, type FormEvent } from "react";
import { ChevronLeft, Download, LoaderCircle } from "lucide-react";
import { toast } from "sonner";

import {
  ElementButton as Button,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  showSaveSuccessToast,
} from "../../components/ui";
import {
  commands,
  type McpInstallPlan,
  type McpPluginDetail,
} from "../../lib/ipc/bindings";
import { AiCommandError, commandData, errorMessage } from "./ipc";
import { safeMarketUrl } from "./mcp-market-config";
import { McpConfigFields } from "./McpConfigFields";
import { manualInstallFields, manualInstallRequest, manualNpmKind, manifestKind, registryKind, remoteAuth } from "./mcp-manual-install";
import "./mcp-plugins.css";

type Props = {
  identifier?: string;
  preparedPlan?: McpInstallPlan;
  displayName?: string | undefined;
  onInstalled: (plugin: McpPluginDetail) => void;
  onManage: (pluginId: string) => void;
  onClose: () => void;
};

const sourceLabels = {
  officialRegistry: "Official Registry",
  curated: "应用兼容清单",
  lobeHub: "LobeHub 受限清单",
  direct: "直接配置",
} as const;

// Closing the configuration panel detaches its stale navigation callback.
// A later visit refreshes the list and reports completion without installing
// again or opening a different plugin.
export function useDetachedInstall(panelOpen: boolean) {
  const path = useSettingsPath("/settings/ai/plugins");
  const client = useQueryClient();
  return useSettingsOperation(path, panelOpen ? [] : ["mcpInstall"], ({ result, error }) => {
    if (result?.kind === "mcpInstall") {
      void client.invalidateQueries({ queryKey: ["mcp-plugins"] });
      showSaveSuccessToast("MCP 服务已安装");
    } else if (error) toast.error(error.message);
  });
}

export function McpInstallPanel({
  identifier,
  displayName,
  preparedPlan,
  onInstalled,
  onManage,
  onClose,
}: Props) {
  const [ownerId] = useState(() => `mcp-install-${crypto.randomUUID()}`);
  const [plan, setPlan] = useState<McpInstallPlan | null>(null);
  const [selectedId, setSelectedId] = useState("");
  const [values, setValues] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(false);
  const [phase, setPhase] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [manual, setManual] = useState(false);
  const [manualValues, setManualValues] = useState<Record<string, string>>({ kind: manualNpmKind });
  const path = useSettingsPath("/settings/ai/plugins");
  const installation = useSettingsOperation(path, ["mcpInstall"], ({ result, error }, operation) => {
    if (operation.subject !== plan?.planId) {
      if (result?.kind === "mcpInstall") showSaveSuccessToast("MCP 服务已安装");
      else if (error) toast.error(error.message);
      return;
    }
    setPhase("");
    if (error) { setError(error.message); return; }
    if (result?.kind !== "mcpInstall") return;
    const currentGeneration = generation.current;
    void runWorkspaceOperation(path, async () => {
      const installed = await commandData(commands.getMcpPlugin({ pluginId: result.value }));
      if (generation.current !== currentGeneration) return;
      onInstalled(installed);
      close();
      if (installed.enabled) showSaveSuccessToast(`${installed.name} 已安装并启用。`);
      else toast.info(installed.testStatus === "authRequired" ? "已安装，请继续配置访问凭据" : "已安装，连接待检查");
    }).catch(() => toast.warning("MCP 服务已安装，请从插件列表查看最新状态"));
  });
  const submitting = installation.pending;
  const initialName = useEffectEvent(() => displayName ?? identifier ?? "");
  const operating = useRef(false);
  const generation = useRef(0);
  const options = plan?.options ?? [];
  const setupUrl = safeMarketUrl(plan?.websiteUrl) ?? safeMarketUrl(plan?.repositoryUrl);
  const selected = useMemo(
    () => options.find((option) => option.id === selectedId) ?? options[0] ?? null,
    [options, selectedId],
  );

  const hasOverrides = Object.entries(values).some(([key, value]) => {
    const field = selected?.fields?.find(item => item.id === key);
    return value !== (field?.kind === "path" ? "" : field?.defaultValue ?? "");
  });
  const submittedPlan = !!plan && installation.pending && installation.entry?.subject === plan.planId;
  const canDetach = submittedPlan && !!identifier && !manual && !hasOverrides &&
    !Object.keys(manualValues).some(key => key !== "kind" && key !== "name");
  useSettingsResidency(path, loading ? "pending" : canDetach ? null : "dirty", hasOverrides);

  useEffect(() => {
    let active = true;
    let preparing = false;
    const prepareOwnerId = `${ownerId}-prepare-${crypto.randomUUID()}`;
    generation.current += 1;
    setManual(false);
    setValues({});
    setManualValues({ kind: manualNpmKind, name: initialName() });
    setPlan(null);
    const cleanup = () => {
      active = false;
      generation.current += 1;
      if (preparing) void commands.cancelMcpPluginOperation(prepareOwnerId);
      if (operating.current) void commands.cancelMcpPluginOperation(ownerId);
    };
    if (preparedPlan || !identifier) {
      setManual(!preparedPlan);
      setPlan(preparedPlan ?? null);
      setSelectedId(preparedPlan?.options?.find(option => option.recommended)?.id ?? "");
      setLoading(false);
      setPhase("");
      setError(null);
      return cleanup;
    }
    setLoading(true);
    setError(null);
    setPhase("正在解析安全安装方案…");
    // A StrictMode probe can unmount before this microtask. Only the surviving
    // panel may start a plan request, and its lease ends with the IPC response.
    void Promise.resolve().then(() => {
      if (!active) return;
      preparing = true;
      return runWorkspaceOperation(path, () => commandData(
        commands.prepareMcpPluginInstall({ ownerId: prepareOwnerId, marketIdentifier: identifier, manual: null }),
      ));
    })
      .then((nextPlan) => {
        if (!active || !nextPlan) return;
        setPlan(nextPlan);
        const preferred = (nextPlan.options ?? []).find((option) => option.recommended)
          ?? nextPlan.options?.[0];
        setSelectedId(preferred?.id ?? "");
      })
      .catch((failure) => {
        if (!active) return;
        if (failure instanceof AiCommandError && failure.detail.code === "mcp_plugin.no_supported_install") {
          setError(null);
          setManual(true);
        } else {
          setError(errorMessage(failure));
        }
      })
      .finally(() => {
        preparing = false;
        if (active) {
          setLoading(false);
          setPhase("");
        }
      });
    return cleanup;
  }, [identifier, ownerId, path, preparedPlan]);

  useEffect(() => {
    if (!selected) {
      setValues({});
      return;
    }
    setValues(
      Object.fromEntries(
        (selected.fields ?? [])
          .filter((field) => field.defaultValue !== null && field.kind !== "path")
          .map((field) => [field.id, field.defaultValue ?? ""]),
      ),
    );
    setError(null);
  }, [selected]);

  const backLabel = manual && plan
    ? selected?.id.startsWith("manual-") ? "返回上次配置" : "使用推荐配置"
    : identifier ? "返回详情" : "关闭";
  const close = () => {
    generation.current += 1;
    setValues({});
    onClose();
  };

  const prepareManual = async () => {
    if (loading || submitting) return;
    const currentGeneration = generation.current;
    try {
      const target = !identifier && manualValues.kind === registryKind
        ? { registryName: (manualValues.registryName ?? "").trim() }
        : !identifier && manualValues.kind === manifestKind
          ? { manifestUrl: (manualValues.manifestUrl ?? "").trim() }
          : identifier
            ? { marketIdentifier: identifier, manual: manualInstallRequest(manualValues) }
            : { direct: manualInstallRequest(manualValues) };
      setLoading(true);
      setError(null);
      setPhase("正在检查安装配置…");
      operating.current = true;
      const nextPlan = await runWorkspaceOperation(path, () => commandData(
        commands.prepareMcpPluginInstall({ ...target, ownerId }),
      ));
      if (generation.current !== currentGeneration) return;
      setPlan(nextPlan);
      setSelectedId(nextPlan.options?.[0]?.id ?? "");
      setManual(false);
    } catch (failure) {
      if (generation.current === currentGeneration) setError(errorMessage(failure));
    } finally {
      operating.current = false;
      if (generation.current === currentGeneration) {
        setLoading(false);
        setPhase("");
      }
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (manual) {
      await prepareManual();
      return;
    }
    if (!plan || !selected || submitting || loading) return;
    const missing = (selected.fields ?? []).find(
      (field) => field.required && !(values[field.id] ?? field.defaultValue ?? "").trim(),
    );
    if (missing) {
      setError(`请填写“${missing.label}”。`);
      return;
    }
    setError(null);
    setPhase(selected.installKind === "remote" ? "正在连接并检查服务…" : "正在安装并检查服务…");
    await installation.start({
      kind: "mcpInstall",
      request: { ownerId, planId: plan.planId, optionId: selected.id, values },
    }, plan.planId);
  };

  return (
    <form
      aria-label="安装 MCP 插件"
      className="mcp-install-panel"
      noValidate
      onSubmit={(event) => void submit(event)}
    >
      <header className="mcp-install-panel__heading">
        <h3>安装 MCP 插件</h3>
        <p>填写服务配置后可测试连接。</p>
      </header>
      <div className="mcp-install-panel__body">
        {loading && (
          <div className="settings-state" role="status">
            <LoaderCircle className="is-spinning" size={18} />
            {phase}
          </div>
        )}
        {plan?.existingPluginId && (
          <div className="mcp-install-dialog__existing">
            <p>该服务已经安装。</p>
            <Button
              className="settings-action settings-action--primary"
              nativeType="button"
              onClick={() => onManage(plan.existingPluginId!)}
            >
              管理插件
            </Button>
          </div>
        )}
        {manual && !loading && !plan?.existingPluginId && (
          <div className="settings-form-grid mcp-install-dialog__form">
            <p className="mcp-install-dialog__oauth settings-form-grid__wide">
              手动配置安装：填写服务信息后，由程序自动完成安装和连接测试。
            </p>
            <McpConfigFields
              disabled={submitting}
              fields={manualInstallFields(manualValues.kind ?? manualNpmKind, !identifier, manualValues.auth)}
              idPrefix="mcp-manual"
              ownerId={ownerId}
              values={{ auth: remoteAuth.detect, ...manualValues }}
              onChange={(id, value) => setManualValues((current) => ({ ...current, [id]: value }))}
            />
          </div>
        )}
        {!manual && plan && !plan.existingPluginId && selected && (
          <div className="settings-form-grid mcp-install-dialog__form">
            <div className="mcp-install-dialog__summary settings-form-grid__wide">
              <strong>{plan.name}</strong>
              <span>{plan.canonicalName}</span>
              <small>
                {selected.id.startsWith("manual-") ? "手动配置" : `安装清单：${sourceLabels[plan.source]}`}
                {selected.installKind !== "remote" && ` · 固定版本 ${selected.version}`}
              </small>
            </div>
            {options.length > 1 && (
              <div className="field-label settings-form-grid__wide">
                <label className="field-label__text" htmlFor="mcp-install-option">安装方式</label>
                <Select value={selected.id} onValueChange={setSelectedId} disabled={submitting}>
                  <SelectTrigger id="mcp-install-option" className="w-full"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    {options.map((option) => (
                      <SelectItem key={option.id} value={option.id}>
                        {option.label}{option.compatibilityMode ? " · 兼容模式" : ""}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            )}
            <McpConfigFields
              disabled={submitting}
              fields={selected.fields ?? []}
              idPrefix="mcp-install"
              ownerId={ownerId}
              values={values}
              onChange={(id, value) => setValues((current) => ({ ...current, [id]: value }))}
            />
            <p className="mcp-install-dialog__oauth settings-form-grid__wide">
              {selected.installKind === "remote"
                ? selected.fields?.some(field => field.secret)
                  ? "请按服务商要求填写凭据。安装后将检查远程连接及服务能力。"
                  : "先测试远程连接。需要登录时，可在配置页打开系统浏览器授权或填写访问令牌。"
                : "将安装本地服务并通过标准输入输出检查连接。请先填写所需密钥和启动参数。"}
            </p>
            {setupUrl && (
              <div className="settings-form-grid__wide">
                <Button className="settings-action settings-action--quiet" nativeType="button" disabled={submitting}
                  title={setupUrl} onClick={() => void commandData(commands.openAiMessageLink(setupUrl))
                    .catch((failure: unknown) => setError(errorMessage(failure)))}>
                  打开服务商说明 · {new URL(setupUrl).hostname}
                </Button>
              </div>
            )}
          </div>
        )}
        {error && <p className="form-error" role="alert">{error}</p>}
        {submitting && phase && (
          <p className="mcp-install-dialog__phase" role="status">
            <LoaderCircle className="is-spinning" size={15} />
            {phase}
          </p>
        )}
      </div>
      <div className="dialog-actions mcp-install-panel__actions">
        <button
          className={manual && plan ? "button button--secondary" : "icon-button"}
          type="button"
          title={backLabel}
          aria-label={backLabel}
          onClick={() => {
            if (manual && plan) {
              setManual(false);
              setError(null);
            } else {
              close();
            }
          }}
        >
          {manual && plan ? backLabel : <><ChevronLeft size={18} aria-hidden="true" /><span className="sr-only">{backLabel}</span></>}
        </button>
        {submitting && installation.entry?.subject === plan?.planId && (
          <Button className="settings-action settings-action--quiet" nativeType="button"
            disabled={installation.cancelling} onClick={() => void installation.cancel()}>
            {installation.cancelling ? "正在取消" : "取消安装"}
          </Button>
        )}
        {!loading && !submitting && !plan?.existingPluginId && !manual && !preparedPlan && (
          <Button
            className="settings-action settings-action--quiet"
            nativeType="button"
            onClick={() => { setManual(true); setError(null); }}
          >
            手动配置安装
          </Button>
        )}
        {(manual || plan) && !plan?.existingPluginId && (
          <Button
            className="settings-action settings-action--primary"
            disabled={loading || submitting || (!manual && !selected)}
            nativeType="submit"
          >
            {submitting
              ? <LoaderCircle className="is-spinning" size={14} />
              : <Download size={14} />}
            {manual ? "下一步" : "安装并测试"}
          </Button>
        )}
      </div>
    </form>
  );
}
