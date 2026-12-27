import { runWorkspaceOperation, useSettingsResidency, useWorkspaceVisible } from "../lib/workspace-resources";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { ElementButton, SettingsGroup, SettingsRow, Switch, showSaveSuccessToast } from "../components/ui";
import { commands, type TaskNotificationSettings } from "../lib/ipc/bindings";

const key = ["task-notifications"] as const;

export default function NotificationSettingsPage() {
  const client = useQueryClient();
  const native = isTauri();
  const visible = useWorkspaceVisible();
  const query = useQuery({
    queryKey: key,
    enabled: native && visible,
    retry: false,
    queryFn: async () => {
      const result = await commands.getTaskNotificationSettings();
      if (result.status === "error") throw result.error;
      return result.data;
    },
  });
  const save = useMutation({
    mutationFn: async (settings: TaskNotificationSettings) => {
      const result = await commands.saveTaskNotificationSettings(settings);
      if (result.status === "error") throw new Error(result.error.message);
      return result.data;
    },
    onSuccess: settings => {
      client.setQueryData(key, settings);
      showSaveSuccessToast("通知设置已保存");
    },
    onError: error => toast.error("通知设置保存失败", { description: error.message }),
  });
  useSettingsResidency("/settings/notifications", save.isPending ? "pending" : "clean");
  const persist = (value: TaskNotificationSettings) => {
    void runWorkspaceOperation("/settings/notifications", () => save.mutateAsync(value)).catch(() => {});
  };
  const settings = query.data;
  const control = (name: keyof TaskNotificationSettings, label: string) => (
    <Switch aria-label={label} checked={settings?.[name] ?? false} disabled={!settings || save.isPending}
      onCheckedChange={enabled => { if (settings) persist({ ...settings, [name]: enabled }); }} />
  );

  return (
    <section className="notification-settings" aria-labelledby="notifications-heading">
      <div className="setting-description">
        <h2 id="notifications-heading">通知</h2>
        <p>选择哪些后台任务完成后发送 Windows 通知。关闭通知后，任务仍会正常运行。</p>
      </div>
      {!native ? <p role="status">请在桌面应用中管理通知。</p> : query.isError ? (
        <SettingsRow title="无法读取通知设置" description="恢复默认设置将重新开启所有任务通知。">
          <ElementButton className="settings-action settings-action--quiet" disabled={save.isPending}
            onClick={() => persist({ agent: true, cloudDocuments: true, knowledgeDocument: true })}>恢复默认设置</ElementButton>
        </SettingsRow>
      ) : !settings ? <p role="status">正在读取通知设置…</p> : (
        <SettingsGroup title="任务完成通知">
          <SettingsRow title="Agent 任务" description="点击通知打开对应的 AI 会话。">{control("agent", "Agent 任务")}</SettingsRow>
          <SettingsRow title="云文档同步" description="点击通知打开云文档。">{control("cloudDocuments", "云文档同步")}</SettingsRow>
          <SettingsRow title="知识库文档处理" description="点击通知查看文档处理记录。">{control("knowledgeDocument", "知识库文档处理")}</SettingsRow>
        </SettingsGroup>
      )}
    </section>
  );
}
