import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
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
import { McpConfigFields } from "./McpConfigFields";
import { manualInstallFields, manualInstallRequest, manualNpmKind, manifestKind, registryKind } from "./mcp-manual-install";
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
  const [submitting, setSubmitting] = useState(false);
  const [phase, setPhase] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [manual, setManual] = useState(false);
  const [manualValues, setManualValues] = useState<Record<string, string>>({ kind: manualNpmKind });
  const generation = useRef(0);
  const options = plan?.options ?? [];
  const selected = useMemo(
    () => options.find((option) => option.id === selectedId) ?? options[0] ?? null,
    [options, selectedId],
  );

  useEffect(() => {
    let active = true;
    const prepareOwnerId = `${ownerId}-prepare-${crypto.randomUUID()}`;
    generation.current += 1;
    setManual(false);
    setManualValues({ kind: manualNpmKind, name: displayName ?? identifier ?? "" });
    setPlan(null);
    setSubmitting(false);
    const cleanup = () => {
      active = false;
      generation.current += 1;
      void commands.cancelMcpPluginOperation(prepareOwnerId);
      void commands.cancelMcpPluginOperation(ownerId);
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
    void commandData(
      commands.prepareMcpPluginInstall({ ownerId: prepareOwnerId, marketIdentifier: identifier, manual: null }),
    )
      .then((nextPlan) => {
        if (!active) return;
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
        if (active) {
          setLoading(false);
          setPhase("");
        }
      });
    return cleanup;
  }, [displayName, identifier, ownerId, preparedPlan]);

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

  const backLabel = manual && plan ? "使用推荐配置" : identifier ? "返回详情" : "关闭";
  const close = () => {
    generation.current += 1;
    setValues({});
    if (loading || submitting) void commands.cancelMcpPluginOperation(ownerId);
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
      const nextPlan = await commandData(commands.prepareMcpPluginInstall({
        ...target, ownerId,
      }));
      if (generation.current !== currentGeneration) return;
      setPlan(nextPlan);
      setSelectedId(nextPlan.options?.[0]?.id ?? "");
      setManual(false);
    } catch (failure) {
      if (generation.current === currentGeneration) setError(errorMessage(failure));
    } finally {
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
    const currentGeneration = generation.current;
    setSubmitting(true);
    setError(null);
    setPhase(selected.installKind === "remote" ? "正在连接并检查服务…" : "正在安装并检查服务…");
    let installed: McpPluginDetail | null = null;
    try {
      installed = await commandData(
        commands.installMcpPlugin({
          ownerId,
          planId: plan.planId,
          optionId: selected.id,
          values,
        }),
      );
      if (generation.current !== currentGeneration) return;
      if (selected.oauthSupported && installed.testStatus === "authRequired") {
        setPhase("请在系统浏览器中完成登录授权…");
        try {
          installed = await commandData(
            commands.authorizeMcpPlugin({ ownerId, pluginId: installed.id }),
          );
          if (generation.current !== currentGeneration) return;
          if (installed.testStatus === "healthy" && !installed.enabled) {
            installed = await commandData(
              commands.setMcpPluginEnabled({
                ownerId,
                pluginId: installed.id,
                enabled: true,
              }),
            );
          }
        } catch (oauthError) {
          if (generation.current !== currentGeneration) return;
          onInstalled(installed);
          close();
          toast.warning("插件已安装，等待授权", {
            description: errorMessage(oauthError),
          });
          return;
        }
      }
      if (generation.current !== currentGeneration) return;
      onInstalled(installed);
      close();
      if (installed.enabled) {
        showSaveSuccessToast(`${installed.name} 已安装并启用。`);
      } else {
        toast.warning("插件已保留为停用状态", {
          description: installed.lastErrorMessage ?? "连接测试未通过，可在插件页编辑后重试。",
        });
      }
    } catch (failure) {
      if (generation.current === currentGeneration) setError(errorMessage(failure));
    } finally {
      if (generation.current === currentGeneration) {
        setSubmitting(false);
        setPhase("");
      }
    }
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
              fields={manualInstallFields(manualValues.kind ?? manualNpmKind, !identifier)}
              idPrefix="mcp-manual"
              ownerId={ownerId}
              values={manualValues}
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
            {selected.oauthSupported && (
              <p className="mcp-install-dialog__oauth settings-form-grid__wide">
                安装后会打开系统浏览器完成 OAuth 登录；无需复制 Token。
              </p>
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
          {manual && plan ? "使用推荐配置" : <><ChevronLeft size={18} aria-hidden="true" /><span className="sr-only">{backLabel}</span></>}
        </button>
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
            {manual ? "下一步" : selected?.oauthSupported ? "安装并授权" : "安装并测试"}
          </Button>
        )}
      </div>
    </form>
  );
}
