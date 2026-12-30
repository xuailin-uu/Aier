import { useContext } from "react";
import { ElementButton, SettingsGroup, SettingsRow } from "../components/ui";
import { ReleaseUpdateContext } from "../features/release-updates";
import { useSettingsResidency } from "../lib/workspace-resources";

export default function AboutSettingsPage() {
  const updates = useContext(ReleaseUpdateContext);
  const status = updates?.status;
  useSettingsResidency("/settings/about", "clean");
  const description = !updates?.desktop ? "请在 Windows 桌面应用中检查更新。"
    : updates.statusError ? "暂时无法读取更新状态，请重新检查。"
    : !status ? "正在读取版本信息…"
    : !status.enabled ? "当前版本未配置签名更新源。"
    : status.available ? `发现新版本 ${status.available.version}，可查看更新日志并安装。`
    : "启动时自动检查更新，之后每 12 小时检查一次。有新版本时，导航栏会显示更新图标。";

  return (
    <section className="about-settings" aria-labelledby="about-heading" data-ready={Boolean(status)}>
      <div className="setting-description">
        <h2 id="about-heading"><button type="button" aria-label="关于 Aier">关于</button></h2>
        <p>Aier{status && ` · 当前版本 ${status.currentVersion}`}</p>
      </div>
      <SettingsGroup title="软件更新">
        <SettingsRow title="检查更新" description={description}>
          <ElementButton className="settings-action" disabled={!updates?.desktop || !status}
            onClick={event => updates?.show(event.currentTarget, "history")}>更新日志</ElementButton>
          <ElementButton className="settings-action settings-action--primary" type="primary"
            disabled={!updates?.desktop || (!status?.enabled && !updates.statusError)}
            onClick={event => updates?.show(event.currentTarget)}>检查更新</ElementButton>
        </SettingsRow>
      </SettingsGroup>
    </section>
  );
}
