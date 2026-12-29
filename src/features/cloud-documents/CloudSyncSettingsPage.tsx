import { useSettingsOperation } from "../../lib/settings-operation";
import { useSettingsResidency, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckCheck, LoaderCircle, Save } from "lucide-react";
import { toast } from "sonner";
import {
  ElementButton as Button,
  SecretField,
  SettingsEditor,
  SettingsRow,
  SettingsGroup,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
  showSaveSuccessToast,
} from "../../components/ui";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { commands, type CloudSyncSettings, type SaveCloudSyncSettingsRequest } from "../../lib/ipc/bindings";
import { cloudData, cloudErrorMessage } from "./ipc";
import "element-theme-default/lib/button.css";

import "./cloud-sync-settings.css";

const defaults = {
  serverUrl: "https://dav.jianguoyun.com/dav/",
  account: "",
  remoteFolder: "Aier",
  autoSyncEnabled: false,
  autoSyncIntervalMinutes: 30,
};
const intervals = [5, 15, 30, 60, 120, 240] as const;
export function CloudSyncSettingsPage() {
  const client = useQueryClient();
  const visible = useWorkspaceVisible();
  const query = useQuery({
    enabled: visible,
    queryKey: ["cloud-sync-settings"],
    queryFn: () => cloudData(commands.getCloudSyncSettings()),
    retry: false,
    refetchOnWindowFocus: false,
    gcTime: 0,
  });
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(defaults);
  const [passwordChanged, setPasswordChanged] = useState(false);
  const [localAction, setBusy] = useState<"save" | "test" | null>(null);
  const probe = useSettingsOperation("/settings/sync", ["syncTest"], ({ result, error }) => {
    if (error) toast.error(error.message);
    else if (result?.kind === "syncTest") toast.success("坚果云连接成功");
  });
  const busy = localAction ?? (probe.pending ? "test" : null);
  const form = useRef<HTMLFormElement>(null);
  const password = useRef<HTMLInputElement>(null);
  const owner = useRef(true);
  const running = useRef(false);
  useEffect(() => {
    owner.current = true;
    return () => {
      owner.current = false;
      if (password.current) password.current.value = "";
    };
  }, []);
  const reset = (settings: CloudSyncSettings | undefined) => {
    setDraft(
      settings
        ? {
            serverUrl: settings.serverUrl,
            account: settings.account,
            remoteFolder: settings.remoteFolder,
            autoSyncEnabled: settings.autoSyncEnabled ?? false,
            autoSyncIntervalMinutes: settings.autoSyncIntervalMinutes ?? 30,
          }
        : defaults,
    );
    if (password.current) password.current.value = "";
    setPasswordChanged(false);
  };
  useEffect(() => {
    if (query.data && !editing) reset(query.data);
  }, [query.data, editing]);
  const dirty =
    editing &&
    (passwordChanged ||
      draft.serverUrl !== (query.data?.serverUrl ?? defaults.serverUrl) ||
      draft.account !== (query.data?.account ?? "") ||
      draft.remoteFolder !== (query.data?.remoteFolder ?? defaults.remoteFolder));
  useSettingsResidency("/settings/sync", localAction ? "pending" : editing ? "dirty" : "clean");
  useProtectWorkspace("/settings/sync", () =>
    dirty ? { description: "坚果云同步配置尚未保存", discard: () => reset(query.data) } : null,
  );
  const request = (): SaveCloudSyncSettingsRequest => ({ ...draft, password: password.current?.value || null });
  const perform = async (
    operation: "save" | "test",
    preference?: Partial<Pick<CloudSyncSettings, "autoSyncEnabled" | "autoSyncIntervalMinutes">>,
  ) => {
    if (running.current || probe.pending) return;
    running.current = true;
    setBusy(operation);
    try {
      if (operation === "save") {
        const saved = await cloudData(commands.saveCloudSyncSettings({ ...request(), ...preference }));
        client.setQueryData(["cloud-sync-settings"], saved);
        if (owner.current) {
          reset(saved);
          setEditing(false);
          if (!preference) showSaveSuccessToast("同步配置已保存");
        }
      } else {
        await probe.start({ kind: "syncTest", request: request() });
      }
    } catch (error) {
      if (owner.current) toast.error(cloudErrorMessage(error));
    } finally {
      running.current = false;
      if (owner.current) setBusy(null);
    }
  };
  return (
    <section className="ai-settings cloud-sync-settings" aria-labelledby="cloud-sync-heading">
      <header className="ai-settings__header">
        <div>
          <h2 id="cloud-sync-heading">同步</h2>
          <p>通过坚果云 WebDAV 在设备之间同步云文档。</p>
        </div>
      </header>
      {query.isPending ? (
        <p className="settings-state">正在读取同步配置…</p>
      ) : query.isError ? (
        <div className="settings-state settings-state--error" role="alert">
          {cloudErrorMessage(query.error)}
          <Button className="settings-action" size="small" onClick={() => void query.refetch()}>重试</Button>
        </div>
      ) : (
        <>
          <SettingsGroup title="坚果云 WebDAV">
            <SettingsRow
              title="同步账号"
              description={query.data?.account || "连接坚果云后，在多台设备间同步云文档。"}
            >
              <Button className="settings-entry__edit" disabled={!!busy} onClick={() => setEditing(true)}>
                {query.data?.account ? "更改连接" : "配置连接"}
              </Button>
            </SettingsRow>
            <SettingsRow title="服务器地址">
              <span>{query.data?.serverUrl || defaults.serverUrl}</span>
            </SettingsRow>
            <SettingsRow title="远程文件夹">
              <span>{query.data?.remoteFolder || defaults.remoteFolder}</span>
            </SettingsRow>
          </SettingsGroup>
          <SettingsGroup title="同步方式">
            <SettingsRow
              title="后台自动同步"
              description={query.data?.hasPassword ? "按指定间隔同步云文档。" : "请先配置坚果云连接。"}
            >
              <Switch
                aria-label="后台自动同步"
                checked={query.data?.autoSyncEnabled ?? false}
                disabled={!query.data?.hasPassword || !!busy}
                onCheckedChange={(autoSyncEnabled) => void perform("save", { autoSyncEnabled })}
              />
            </SettingsRow>
            <SettingsRow title="后台同步间隔" description="开启自动同步后生效。">
              <Select
                value={String(query.data?.autoSyncIntervalMinutes ?? 30)}
                disabled={!query.data?.autoSyncEnabled || !!busy}
                onValueChange={(value) => void perform("save", { autoSyncIntervalMinutes: Number(value) })}
              >
                <SelectTrigger aria-label="后台同步间隔">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {intervals.map((minutes) => (
                    <SelectItem key={minutes} value={String(minutes)}>
                      {minutes < 60 ? minutes + " 分钟" : minutes / 60 + " 小时"}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </SettingsRow>
          </SettingsGroup>
          {editing && (
            <SettingsEditor
              title="坚果云 WebDAV"
              className="cloud-sync-settings"
              busy={!!busy}
              onClose={() => {
                reset(query.data);
                setEditing(false);
              }}
              footer={
                <div className="cloud-sync-settings__actions dialog-actions">
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={!!busy}
                    nativeType="button"
                    onClick={() => void perform("test")}
                  >
                    {busy === "test" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <CheckCheck size={15} />
                    )}
                    测试连接
                  </Button>
                  <Button
                    className="settings-action settings-action--primary"
                    nativeType="button"
                    disabled={!!busy}
                    onClick={() => form.current?.requestSubmit()}
                    type="primary"
                  >
                    {busy === "save" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <Save size={15} />
                    )}
                    保存
                  </Button>
                </div>
              }
            >
              <form
                ref={form}
                onSubmit={(event) => {
                  event.preventDefault();
                  void perform("save");
                }}
              >
                <fieldset disabled={busy !== null}>
                  <button type="submit" hidden>保存</button>
                  <label>
                    服务器地址
                    <input
                      className="settings-field-control"
                      type="url"
                      required
                      value={draft.serverUrl}
                      onChange={(event) => setDraft({ ...draft, serverUrl: event.target.value })}
                    />
                  </label>
                  <label>
                    坚果云账号
                    <input
                      className="settings-field-control"
                      autoComplete="username"
                      required
                      maxLength={254}
                      value={draft.account}
                      onChange={(event) => setDraft({ ...draft, account: event.target.value })}
                    />
                  </label>
                  <label>
                    应用密码
                    <SecretField
                      label="应用密码"
                      password
                      saved={query.data?.hasPassword && draft.account === query.data.account ? { type: "cloudPassword" } : undefined}
                      ref={password}
                      maxLength={1024}
                      placeholder="填写坚果云第三方应用密码"
                      onChange={() => setPasswordChanged(true)}
                    />
                  </label>
                  <label>
                    同步目录
                    <input
                      className="settings-field-control"
                      required
                      maxLength={48}
                      value={draft.remoteFolder}
                      onChange={(event) => setDraft({ ...draft, remoteFolder: event.target.value })}
                    />
                  </label>
                  <p className="cloud-sync-settings__hint">
                    多台设备填写同一个同步目录。应用密码经 Windows
                    加密保存；连接测试使用当前填写的配置，不会自动保存。
                  </p>
                </fieldset>
              </form>
            </SettingsEditor>
          )}
        </>
      )}
    </section>
  );
}
