import { useEffect, useMemo, useState, type FormEvent } from "react";
import { Download, LoaderCircle, X } from "lucide-react";
import { Dialog } from "radix-ui";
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
import { commandData, errorMessage } from "./ipc";
import { McpConfigFields } from "./McpConfigFields";
import "./mcp-plugins.css";

type Props = {
  identifier: string | null;
  open: boolean;
  onInstalled: (plugin: McpPluginDetail) => void;
  onManage: (pluginId: string) => void;
  onOpenChange: (open: boolean) => void;
};

const sourceLabels = {
  officialRegistry: "Official Registry",
  curated: "应用兼容清单",
  lobeHub: "LobeHub 受限清单",
} as const;

export function McpInstallDialog({
  identifier,
  open,
  onInstalled,
  onManage,
  onOpenChange,
}: Props) {
  const [ownerId] = useState(() => `mcp-install-${crypto.randomUUID()}`);
  const [plan, setPlan] = useState<McpInstallPlan | null>(null);
  const [selectedId, setSelectedId] = useState("");
  const [values, setValues] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [phase, setPhase] = useState("");
  const [error, setError] = useState<string | null>(null);
  const options = plan?.options ?? [];
  const selected = useMemo(
    () => options.find((option) => option.id === selectedId) ?? options[0] ?? null,
    [options, selectedId],
  );

  useEffect(() => {
    if (!open || !identifier) return;
    let active = true;
    setPlan(null);
    setLoading(true);
    setError(null);
    setPhase("正在解析安全安装方案…");
    void commandData(
      commands.prepareMcpPluginInstall({ ownerId, marketIdentifier: identifier }),
    )
      .then((nextPlan) => {
        if (!active) return;
        setPlan(nextPlan);
        const preferred = (nextPlan.options ?? []).find((option) => option.recommended)
          ?? nextPlan.options?.[0];
        setSelectedId(preferred?.id ?? "");
      })
      .catch((failure) => active && setError(errorMessage(failure)))
      .finally(() => {
        if (active) {
          setLoading(false);
          setPhase("");
        }
      });
    return () => {
      active = false;
    };
  }, [identifier, open, ownerId]);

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

  const close = (nextOpen: boolean) => {
    if (!nextOpen && (loading || submitting)) {
      void commands.cancelMcpPluginOperation(ownerId);
    }
    onOpenChange(nextOpen);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!plan || !selected || submitting) return;
    const missing = (selected.fields ?? []).find(
      (field) => field.required && !(values[field.id] ?? field.defaultValue ?? "").trim(),
    );
    if (missing) {
      setError(`请填写“${missing.label}”。`);
      return;
    }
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
      if (selected.oauthSupported && installed.testStatus === "authRequired") {
        setPhase("请在系统浏览器中完成登录授权…");
        try {
          installed = await commandData(
            commands.authorizeMcpPlugin({ ownerId, pluginId: installed.id }),
          );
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
          onInstalled(installed);
          close(false);
          toast.warning("插件已安装，等待授权", {
            description: errorMessage(oauthError),
          });
          return;
        }
      }
      onInstalled(installed);
      close(false);
      if (installed.enabled) {
        showSaveSuccessToast(`${installed.name} 已安装并启用。`);
      } else {
        toast.warning("插件已保留为停用状态", {
          description: installed.lastErrorMessage ?? "连接测试未通过，可在插件页编辑后重试。",
        });
      }
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setSubmitting(false);
      setPhase("");
    }
  };

  return (
    <Dialog.Root open={open} onOpenChange={close}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small mcp-install-dialog">
          <form noValidate onSubmit={(event) => void submit(event)}>
            <div className="dialog-heading">
              <div>
                <Dialog.Title>安装 MCP 插件</Dialog.Title>
                <Dialog.Description>
                  只执行已解析的固定版本清单；测试不会调用任何工具。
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

            {loading && (
              <div className="settings-state" role="status">
                <LoaderCircle className="is-spinning" size={18} />
                {phase}
              </div>
            )}
            {plan?.existingPluginId && (
              <div className="mcp-install-dialog__existing">
                <p>该市场服务已经安装。</p>
                <Button
                  className="settings-action settings-action--primary"
                  nativeType="button"
                  onClick={() => onManage(plan.existingPluginId!)}
                >
                  管理插件
                </Button>
              </div>
            )}
            {plan && !plan.existingPluginId && selected && (
              <div className="settings-form-grid mcp-install-dialog__form">
                <div className="mcp-install-dialog__summary settings-form-grid__wide">
                  <strong>{plan.name}</strong>
                  <span>{plan.canonicalName}</span>
                  <small>安装清单：{sourceLabels[plan.source]} · 固定版本 {selected.version}</small>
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
            <div className="dialog-actions">
              <Dialog.Close
                className="el-button settings-action settings-action--quiet"
              >
                取消
              </Dialog.Close>
              {plan && !plan.existingPluginId && (
                <Button
                  className="settings-action settings-action--primary"
                  disabled={loading || submitting || !selected}
                  nativeType="submit"
                >
                  {submitting
                    ? <LoaderCircle className="is-spinning" size={14} />
                    : <Download size={14} />}
                  {selected?.oauthSupported ? "安装并授权" : "安装并测试"}
                </Button>
              )}
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
