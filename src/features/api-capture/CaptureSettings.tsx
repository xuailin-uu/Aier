import { useState } from "react";
import { Tabs } from "radix-ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { ShieldCheck, ShieldOff, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { ConfirmDialog, CopyButton, ElementButton, showSaveSuccessToast } from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import { captureData, captureError } from "./api";
export function CaptureSettings() {
  const client = useQueryClient();
  const certificate = useQuery({ queryKey: ["capture-certificate"], queryFn: () => captureData(commands.getCaptureCertificate()), enabled: isTauri(), retry: false });
  const [confirmation, setConfirmation] = useState<"install" | "remove" | null>(null);
  const [pending, setPending] = useState(false);
  async function changeTrust() {
    if (!confirmation || pending) return;
    setPending(true);
    try {
      const next = await captureData(commands.trustCaptureCertificate(confirmation === "install", true));
      client.setQueryData(["capture-certificate"], next);
      showSaveSuccessToast(next.installed ? "调试证书已安装" : "调试证书已移除"); setConfirmation(null);
    } catch (error) { toast.error(captureError(error)); } finally { setPending(false); }
  }
  return <Tabs.Root className="capture-settings" defaultValue="https" aria-label="接口配置">
    <Tabs.List className="capture-settings__tabs" aria-label="配置分类"><Tabs.Trigger value="https"><ShieldCheck size={16} />HTTPS 证书</Tabs.Trigger></Tabs.List>
    <Tabs.Content value="https" className="capture-settings__panel">
      <div className="capture-settings__row"><span>证书状态</span><strong className="capture-certificate-status" data-installed={certificate.data?.installed}>{!isTauri() ? "仅 Windows 可用" : certificate.isPending ? "检查中…" : certificate.error ? "检查失败" : certificate.data?.installed ? "已安装" : "未安装"}</strong><button type="button" className="icon-button" title="刷新证书状态" aria-label="刷新证书状态" disabled={!isTauri() || certificate.isFetching || pending} onClick={() => void certificate.refetch()}><RefreshCw size={16} /></button></div>
      {certificate.error && <p role="alert" className="capture-settings__error">{captureError(certificate.error)}</p>}
      <div className="capture-settings__row"><span>证书名称</span><span className="capture-settings__value">{certificate.data?.subject ?? "Developer Toolbox Local Capture CA"}</span></div>
      <div className="capture-settings__row"><span>信任范围</span><span className="capture-settings__value">当前用户</span></div>
      {certificate.data?.fingerprint && <div className="capture-settings__row"><span>SHA-256</span><code>{certificate.data.fingerprint}</code><CopyButton className="icon-button capture-icon-copy" title="复制证书指纹" text={certificate.data.fingerprint} idleLabel="复制证书指纹" /></div>}
      <div className="capture-settings__actions">
        <ElementButton type="primary" disabled={!certificate.data?.available || certificate.data.installed || pending} onClick={() => setConfirmation("install")}><ShieldCheck size={16} />安装证书</ElementButton>
        <ElementButton className="capture-settings__remove" disabled={!certificate.data?.installed || pending} onClick={() => setConfirmation("remove")}><ShieldOff size={16} />移除证书</ElementButton>
      </div>
    </Tabs.Content>
    <ConfirmDialog open={confirmation !== null} title={confirmation === "install" ? "安装 HTTPS 调试证书" : "移除调试证书信任"} description={confirmation === "install" ? "将在当前用户的受信任根证书中安装本应用的调试证书，使经此代理的 HTTPS 内容可被解密。当前捕获会先停止；完成后请重新启动捕获。" : "只移除本应用的调试证书信任，并停止当前捕获。已有捕获数据保留，之后的 HTTPS 流量将以未解密隧道转发。"} confirmLabel={confirmation === "install" ? "安装证书" : "移除信任"} confirmVariant={confirmation === "install" ? "primary" : "destructive"} pending={pending} onOpenChange={open => { if (!open) setConfirmation(null); }} onConfirm={changeTrust} />
  </Tabs.Root>;
}
