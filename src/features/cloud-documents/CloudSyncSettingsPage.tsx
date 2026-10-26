import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckCheck, LoaderCircle, Save } from "lucide-react";
import { toast } from "sonner";
import { ElementButton as Button, ElementCard as Card, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch, showSaveSuccessToast } from "../../components/ui";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { commands, type CloudSyncSettings, type SaveCloudSyncSettingsRequest } from "../../lib/ipc/bindings";
import { cloudData, cloudErrorMessage } from "./ipc";
import "element-theme-default/lib/button.css";
import "element-theme-default/lib/card.css";
import "./cloud-sync-settings.css";

const defaults = { serverUrl: "https://dav.jianguoyun.com/dav/", account: "", remoteFolder: "DeveloperToolbox", autoSyncEnabled: false, autoSyncIntervalMinutes: 30 };
const intervals = [5, 15, 30, 60, 120, 240] as const;
export function CloudSyncSettingsPage() {
  const client = useQueryClient();
  const query = useQuery({ queryKey: ["cloud-sync-settings"], queryFn: () => cloudData(commands.getCloudSyncSettings()), retry: false, refetchOnWindowFocus: false, gcTime: 0 });
  const [draft, setDraft] = useState(defaults);
  const [passwordChanged, setPasswordChanged] = useState(false);
  const [busy, setBusy] = useState<"save" | "test" | null>(null);
  const password = useRef<HTMLInputElement>(null);
  const owner = useRef(true); const running = useRef(false);
  useEffect(() => { owner.current = true; return () => { owner.current = false; if (password.current) password.current.value = ""; }; }, []);
  const reset = (settings: CloudSyncSettings | undefined) => { setDraft(settings ? { serverUrl: settings.serverUrl, account: settings.account, remoteFolder: settings.remoteFolder, autoSyncEnabled: settings.autoSyncEnabled ?? false, autoSyncIntervalMinutes: settings.autoSyncIntervalMinutes ?? 30 } : defaults); if (password.current) password.current.value = ""; setPasswordChanged(false); };
  useEffect(() => { if (query.data) reset(query.data); }, [query.data]);
  const dirty = passwordChanged || (query.data && (draft.serverUrl !== query.data.serverUrl || draft.account !== query.data.account || draft.remoteFolder !== query.data.remoteFolder || draft.autoSyncEnabled !== (query.data.autoSyncEnabled ?? false) || draft.autoSyncIntervalMinutes !== (query.data.autoSyncIntervalMinutes ?? 30)));
  useProtectWorkspace("/settings/sync", () => dirty ? { description: "坚果云同步配置尚未保存", discard: () => reset(query.data) } : null);
  const request = (): SaveCloudSyncSettingsRequest => ({ ...draft, password: password.current?.value || null });
  const perform = async (operation: "save" | "test") => {
    if (running.current) return; running.current = true; setBusy(operation);
    try {
      if (operation === "save") {
        const saved = await cloudData(commands.saveCloudSyncSettings(request()));
        client.setQueryData(["cloud-sync-settings"], saved);
        if (owner.current) { reset(saved); showSaveSuccessToast("同步配置已保存"); }
      } else {
        await cloudData(commands.testCloudSyncConnection(request()));
        if (owner.current) toast.success("坚果云连接成功");
      }
    } catch (error) { if (owner.current) toast.error(cloudErrorMessage(error)); }
    finally { running.current = false; if (owner.current) setBusy(null); }
  };
  return <section className="ai-settings cloud-sync-settings" aria-labelledby="cloud-sync-heading">
    <header className="ai-settings__header"><div><h2 id="cloud-sync-heading">同步</h2><p>保存坚果云配置后，可手动同步或按设置的间隔在后台同步文档。</p></div></header>
    {query.isPending ? <p className="settings-state">正在读取同步配置…</p> : query.isError ? <div className="settings-state settings-state--error" role="alert">{cloudErrorMessage(query.error)}<Button onClick={() => void query.refetch()}>重试</Button></div> : <Card header="坚果云 WebDAV">
      <form onSubmit={event => { event.preventDefault(); void perform("save"); }}>
        <fieldset disabled={busy !== null}>
          <label>服务器地址<input className="settings-field-control" type="url" required value={draft.serverUrl} onChange={event => setDraft({ ...draft, serverUrl: event.target.value })} /></label>
          <label>坚果云账号<input className="settings-field-control" autoComplete="username" required maxLength={254} value={draft.account} onChange={event => setDraft({ ...draft, account: event.target.value })} /></label>
          <label>应用密码<input ref={password} className="settings-field-control" type="password" autoComplete="new-password" maxLength={1024} placeholder={query.data?.hasPassword ? "已保存，留空保留现有密码" : "填写坚果云第三方应用密码"} onChange={() => setPasswordChanged(true)} /></label>
          <label>同步目录<input className="settings-field-control" required maxLength={48} value={draft.remoteFolder} onChange={event => setDraft({ ...draft, remoteFolder: event.target.value })} /></label>
          <div className="cloud-sync-settings__auto"><div><label htmlFor="cloud-auto-sync">自动同步</label><p className="cloud-sync-settings__hint">应用运行期间按间隔后台同步；后台同步不显示 Toast。</p></div><Switch id="cloud-auto-sync" checked={draft.autoSyncEnabled} onCheckedChange={checked => setDraft({ ...draft, autoSyncEnabled: checked })} /></div>
          <div className="cloud-sync-settings__interval"><label htmlFor="cloud-auto-sync-interval">后台同步间隔</label><Select value={String(draft.autoSyncIntervalMinutes)} disabled={!draft.autoSyncEnabled} onValueChange={value => setDraft({ ...draft, autoSyncIntervalMinutes: Number(value) })}><SelectTrigger id="cloud-auto-sync-interval" aria-label="后台同步间隔"><SelectValue /></SelectTrigger><SelectContent>{intervals.map(minutes => <SelectItem key={minutes} value={String(minutes)}>{minutes < 60 ? `${minutes} 分钟` : `${minutes / 60} 小时`}</SelectItem>)}</SelectContent></Select></div>
          <p className="cloud-sync-settings__hint">多台设备填写同一个同步目录。应用密码经 Windows 加密保存；连接测试使用当前填写的配置，不会自动保存。</p>
          <div className="cloud-sync-settings__actions">
            <Button nativeType="button" onClick={() => void perform("test")}><span>{busy === "test" ? <LoaderCircle className="is-spinning" size={15} /> : <CheckCheck size={15} />}测试连接</span></Button>
            <Button nativeType="submit" type="primary"><span>{busy === "save" ? <LoaderCircle className="is-spinning" size={15} /> : <Save size={15} />}保存</span></Button>
          </div>
        </fieldset>
      </form>
    </Card>}
  </section>;
}
