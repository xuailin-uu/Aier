import * as Tabs from "../../components/ui/ResponsiveTabs";
import { lazy, Suspense, useState } from "react";

import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { Clock, ShieldCheck, ShieldOff, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { ConfirmDialog, CopyButton, ElementButton, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, showSaveSuccessToast } from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import { captureData, captureError } from "./api";
const EnvironmentSettings = lazy(() => import("../api-collections").then(module => ({ default: module.CollectionEnvironmentSettings })));
export function CaptureSettings({ active = true }: { active?: boolean }) {
  const [environmentsOpened, setEnvironmentsOpened] = useState(false);
  const client = useQueryClient();
  const certificate = useQuery({ queryKey: ["capture-certificate"], queryFn: () => captureData(commands.getCaptureCertificate()), enabled: active && isTauri(), retry: false });
  const [confirmation, setConfirmation] = useState<"install" | "remove" | null>(null);
  const [pending, setPending] = useState(false);
  useWorkspaceLease("/api", pending, "pending");
  useWorkspaceTabLease("/api", confirmation !== null);
  async function changeTrust() {
    if (!confirmation || pending) return;
    setPending(true);
    try {
      const next = await captureData(commands.trustCaptureCertificate(confirmation === "install", true));
      client.setQueryData(["capture-certificate"], next);
      showSaveSuccessToast(next.installed ? "调试证书已安装" : "调试证书已移除"); setConfirmation(null);
    } catch (error) { toast.error(captureError(error)); } finally { setPending(false); }
  }
  return <Tabs.Root hidden={!active} className="capture-settings" defaultValue="https" onValueChange={value => { if (value === "environment") setEnvironmentsOpened(true); }} aria-label="接口配置">
    <Tabs.List variant="underline" className="capture-settings__tabs" aria-label="配置分类"><Tabs.Trigger value="https"><ShieldCheck size={16} />HTTPS 证书</Tabs.Trigger><Tabs.Trigger value="history"><Clock size={16} />历史缓存</Tabs.Trigger><Tabs.Trigger value="environment">环境变量</Tabs.Trigger></Tabs.List>
    <Tabs.Content value="https" className="capture-settings__panel">
      <div className="capture-settings__row"><span>证书状态</span><strong className="capture-certificate-status" data-installed={certificate.data?.installed}>{!isTauri() ? "仅 Windows 可用" : certificate.isPending ? "检查中…" : certificate.error ? "检查失败" : certificate.data?.installed ? "已安装" : "未安装"}</strong><button type="button" className="icon-button" title="刷新证书状态" aria-label="刷新证书状态" disabled={!isTauri() || certificate.isFetching || pending} onClick={() => void certificate.refetch()}><RefreshCw size={16} /></button></div>
      {certificate.error && <p role="alert" className="capture-settings__error">{captureError(certificate.error)}</p>}
      <div className="capture-settings__row"><span>证书名称</span><span className="capture-settings__value">{certificate.data?.subject ?? "Aier Local Capture CA"}</span></div>
      <div className="capture-settings__row"><span>信任范围</span><span className="capture-settings__value">当前用户</span></div>
      {certificate.data?.fingerprint && <div className="capture-settings__row"><span>SHA-256</span><code>{certificate.data.fingerprint}</code><CopyButton iconOnly title="复制证书指纹" text={certificate.data.fingerprint} idleLabel="复制证书指纹" /></div>}
      <div className="capture-settings__actions">
        <ElementButton type="primary" disabled={!certificate.data?.available || certificate.data.installed || pending} onClick={() => setConfirmation("install")}><ShieldCheck size={16} />安装证书</ElementButton>
        <ElementButton className="capture-settings__remove" disabled={!certificate.data?.installed || pending} onClick={() => setConfirmation("remove")}><ShieldOff size={16} />移除证书</ElementButton>
      </div>
    </Tabs.Content>
    <Tabs.Content value="history" className="capture-settings__panel"><CaptureHistoryCacheSettings /></Tabs.Content>
    <Tabs.Content value="environment" forceMount className="capture-settings__environments">{environmentsOpened && <Suspense fallback={<p className="collection-empty">正在加载环境变量…</p>}><EnvironmentSettings /></Suspense>}</Tabs.Content>
    <ConfirmDialog open={confirmation !== null} title={confirmation === "install" ? "安装 HTTPS 调试证书" : "移除调试证书信任"} description={confirmation === "install" ? "将在当前用户的受信任根证书中安装本应用的调试证书，使经此代理的 HTTPS 内容可被解密。当前捕获会先停止；完成后请重新启动捕获。" : "只移除本应用的调试证书信任，并停止当前捕获。已有捕获数据保留，之后的 HTTPS 流量将以未解密隧道转发。"} confirmLabel={confirmation === "install" ? "安装证书" : "移除信任"} confirmVariant={confirmation === "install" ? "primary" : "destructive"} pending={pending} onOpenChange={open => { if (!open) setConfirmation(null); }} onConfirm={changeTrust} />
  </Tabs.Root>;
}
function CaptureHistoryCacheSettings() {
  const client = useQueryClient();
  const settings = useQuery({ queryKey: ["capture-history-settings"], queryFn: () => captureData(commands.getCaptureHistorySettings()), enabled: isTauri(), retry: false });
  const [choice, setChoice] = useState<string | null>(null);
  const [custom, setCustom] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  useWorkspaceLease("/api", pending, "pending");
  const savedDays = settings.data?.retentionDays ?? 7;
  const value = choice ?? ([1, 7, 30].includes(savedDays) ? String(savedDays) : "custom");
  const text = custom ?? String(savedDays);
  const days = value === "custom" ? Number(text) : Number(value);
  const valid = (value !== "custom" || /^\d+$/.test(text)) && Number.isInteger(days) && days >= 1 && days <= 3650;
  useWorkspaceTabDraft("/api", (choice !== null || custom !== null) && (!valid || days !== savedDays),
    "历史缓存设置有未保存的更改。", () => { setChoice(null); setCustom(null); });
  async function save() {
    if (!valid || pending || !settings.data) return;
    setPending(true);
    try {
      const next = await captureData(commands.saveCaptureHistorySettings({ retentionDays: days }));
      client.setQueryData(["capture-history-settings"], next);
      setChoice(null);
      setCustom(null);
      await client.invalidateQueries({ queryKey: ["api-history", "debug"] });
      showSaveSuccessToast("缓存时间已保存");
    } catch (error) { toast.error(captureError(error)); } finally { setPending(false); }
  }
  return <form className="capture-history-settings" onSubmit={event => { event.preventDefault(); void save(); }}>
    <div className="capture-settings__row"><label htmlFor="capture-history-retention">调试历史缓存时间</label><Select value={value} onValueChange={setChoice} disabled={!settings.data || pending}><SelectTrigger id="capture-history-retention" className="capture-history-retention"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="1">1 天</SelectItem><SelectItem value="7">7 天</SelectItem><SelectItem value="30">30 天</SelectItem><SelectItem value="custom">自定义</SelectItem></SelectContent></Select></div>
    {value === "custom" && <div className="capture-settings__row"><label htmlFor="capture-history-days">自定义天数</label><span className="field-label"><input id="capture-history-days" className="capture-history-retention" type="number" min={1} max={3650} step={1} inputMode="numeric" value={text} aria-invalid={!valid} disabled={pending || !settings.data} onChange={event => setCustom(event.target.value)} /></span><span>天</span></div>}
    {settings.error && <p className="capture-settings__error" role="alert">{captureError(settings.error)}</p>}
    {!valid && <p className="capture-settings__error" role="alert">请输入 1–3650 的整数天数</p>}
    <p className="capture-settings__hint">停止捕获后保存会话。到期记录会在读取或保存历史时清理，缩短缓存时间会立即清理过期记录。</p>
    <div className="capture-settings__actions"><ElementButton type="primary" nativeType="submit" disabled={!isTauri() || !settings.data || pending || !valid}>{pending ? "保存中…" : "保存"}</ElementButton></div>
  </form>;
}
