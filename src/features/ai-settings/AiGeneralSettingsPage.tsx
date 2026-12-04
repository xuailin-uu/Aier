import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CircleAlert,
  FileArchive,
  LoaderCircle,
  Save,
  Terminal,
} from "lucide-react";

import "element-theme-default/lib/button.css";
import "element-theme-default/lib/card.css";

import {
  ElementButton as Button,
  ElementCard as Card,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  showSaveSuccessToast,
} from "../../components/ui";
import { commands, type AiGeneralSettings } from "../../lib/ipc/bindings";
import {
  MAX_CONTEXT_COMPRESSION_MAX_TOKENS,
  MIN_CONTEXT_COMPRESSION_MAX_TOKENS,
  parseContextCompressionMaxTokens,
} from "./ai-general-settings-form";
import { commandData, errorMessage } from "./ipc";
import {
  isProjectTerminalPreference,
  projectTerminalOptions,
  readProjectTerminalPreference,
  saveProjectTerminalPreference,
} from "./project-terminal-preference";

export const aiGeneralSettingsQueryKey = ["ai", "general-settings"] as const;

type Notice = {
  kind: "error";
  message: string;
};

function draftFrom(settings: AiGeneralSettings): string {
  return String(settings.contextCompressionMaxTokens);
}

export function AiGeneralSettingsPage() {
  const queryClient = useQueryClient();
  const settingsQuery = useQuery({
    queryKey: aiGeneralSettingsQueryKey,
    queryFn: () => commandData(commands.getAiGeneralSettings()),
  });
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  useEffect(() => {
    if (settingsQuery.data) setDraft(draftFrom(settingsQuery.data));
  }, [settingsQuery.data]);

  const visibleDraft = useMemo(
    () => draft ?? (settingsQuery.data ? draftFrom(settingsQuery.data) : ""),
    [draft, settingsQuery.data],
  );
  const maxTokens = parseContextCompressionMaxTokens(visibleDraft);

  const save = async () => {
    if (maxTokens === null || saving) return;
    setSaving(true);
    setNotice(null);
    try {
      const settings = await commandData(
        commands.updateAiGeneralSettings({
          contextCompressionMaxTokens: maxTokens,
        }),
      );
      queryClient.setQueryData(aiGeneralSettingsQueryKey, settings);
      setDraft(draftFrom(settings));
      showSaveSuccessToast("AI 通用设置已保存。");
    } catch (error) {
      setNotice({ kind: "error", message: errorMessage(error) });
    } finally {
      setSaving(false);
    }
  };

  const [savedTerminal, setSavedTerminal] = useState(readProjectTerminalPreference);
  const [terminal, setTerminal] = useState(savedTerminal);
  const saveTerminal = () => {
    setNotice(null);
    try {
      saveProjectTerminalPreference(terminal);
      setSavedTerminal(terminal);
      showSaveSuccessToast("项目终端设置已保存。");
    } catch {
      setNotice({ kind: "error", message: "无法保存项目终端设置。" });
    }
  };

  return (
    <section className="ai-settings ai-general-settings" aria-labelledby="ai-general-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="ai-general-heading">通用</h2>
          <p>配置所有 AI 会话共用的上下文处理策略。</p>
        </div>
      </header>

      {notice && (
        <div
          className="settings-notice ai-general-settings__notice ai-general-settings__notice--error"
          role="alert"
        >
          <CircleAlert aria-hidden="true" size={16} />
          <span>{notice.message}</span>
        </div>
      )}

      <Card
        className="ai-general-settings__card"
        bodyStyle={{ padding: "var(--space-4)" }}
        header={(
          <div className="ai-general-settings__card-heading">
            <span className="ai-general-settings__card-icon" aria-hidden="true"><Terminal size={18} /></span>
            <div>
              <h3>项目终端</h3>
              <p>新打开的侧边栏终端使用此设置。</p>
            </div>
          </div>
        )}
      >
        <div className="ai-general-settings__row">
          <div className="ai-general-settings__field">
            <label htmlFor="ai-project-terminal-shell">默认终端</label>
            <Select value={terminal} onValueChange={(value) => {
              if (isProjectTerminalPreference(value)) setTerminal(value);
            }}>
              <SelectTrigger id="ai-project-terminal-shell" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {projectTerminalOptions.map(({ value, label }) => <SelectItem key={value} value={value}>{label}</SelectItem>)}
              </SelectContent>
            </Select>
          </div>
          <Button className="settings-action settings-action--primary" disabled={terminal === savedTerminal} onClick={saveTerminal}>
            <Save aria-hidden="true" size={15} />保存
          </Button>
        </div>
      </Card>

      {settingsQuery.isLoading ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />正在读取 AI 通用设置…
        </div>
      ) : settingsQuery.isError ? (
        <div className="settings-state settings-state--error">
          {errorMessage(settingsQuery.error)}
        </div>
      ) : (
        <Card
          className="ai-general-settings__card"
          bodyStyle={{ padding: "var(--space-4)" }}
          header={(
            <div className="ai-general-settings__card-heading">
              <span className="ai-general-settings__card-icon" aria-hidden="true">
                <FileArchive size={18} />
              </span>
              <div>
                <h3>上下文压缩</h3>
                <p>保留完整聊天记录，用模型摘要替代请求中的较早消息。</p>
              </div>
            </div>
          )}
        >
          <div className="ai-general-settings__row">
            <label className="ai-general-settings__field">
              <span>压缩摘要最大输出 Tokens</span>
              <input
                aria-describedby={maxTokens === null ? "context-compression-help context-compression-error" : "context-compression-help"}
                aria-invalid={maxTokens === null || undefined}
                className="settings-field-control"
                inputMode="numeric"
                max={MAX_CONTEXT_COMPRESSION_MAX_TOKENS}
                min={MIN_CONTEXT_COMPRESSION_MAX_TOKENS}
                step={256}
                type="number"
                value={visibleDraft}
                onChange={(event) => {
                  setDraft(event.target.value);
                  setNotice(null);
                }}
              />
            </label>
            <Button
              className="settings-action settings-action--primary"
              disabled={maxTokens === null || saving}
              loading={saving}
              onClick={() => void save()}
            >
              <Save aria-hidden="true" size={15} />保存
            </Button>
          </div>
          <p className="ai-general-settings__help" id="context-compression-help">
            默认 8000。实际输出还会受当前模型上下文窗口限制；会话接近窗口上限时自动压缩，也可在聊天框使用 /压缩 主动执行。
          </p>
          {maxTokens === null && (
            <p className="form-error" id="context-compression-error" role="alert">
              请输入 {MIN_CONTEXT_COMPRESSION_MAX_TOKENS} 到 {MAX_CONTEXT_COMPRESSION_MAX_TOKENS} 之间的整数。
            </p>
          )}
        </Card>
      )}
    </section>
  );
}
