import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CircleAlert,
  FileArchive,
  ListCollapse,
  ListOrdered,
  LoaderCircle,
  Palette,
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
import {
  isAgentProcessDisplay,
  saveAgentProcessDisplay,
  useAgentProcessDisplay,
  type AgentProcessDisplay,
} from "../../stores/agent-process-display";
import { commands, type AiGeneralSettings } from "../../lib/ipc/bindings";
import {
  isContextPopupStyle,
  saveContextPopupStyle,
  useContextPopupStyle,
  type ContextPopupStyle,
} from "../../stores/context-popup-style";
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

import { saveAgentMessageDelivery, useAgentMessageDelivery, type AgentMessageDelivery } from "./agent-delivery-preference";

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

  const savedDisplay = useAgentProcessDisplay();
  const [displayDraft, setDisplayDraft] = useState<AgentProcessDisplay | null>(null);
  const display = displayDraft ?? savedDisplay;
  const saveDisplay = () => {
    setNotice(null);
    try {
      saveAgentProcessDisplay(display);
      setDisplayDraft(null);
      showSaveSuccessToast("对话过程展示方式已保存。");
    } catch {
      setNotice({ kind: "error", message: "无法保存对话过程展示方式。" });
    }
  };

  const savedDelivery = useAgentMessageDelivery();
  const [delivery, setDelivery] = useState<AgentMessageDelivery>(savedDelivery);
  const saveDelivery = () => {
    setNotice(null);
    try {
      saveAgentMessageDelivery(delivery);
      showSaveSuccessToast("消息发送方式已保存。");
    } catch {
      setNotice({ kind: "error", message: "无法保存消息发送方式。" });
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

  const savedPopupStyle = useContextPopupStyle();
  const [popupDraft, setPopupDraft] = useState<ContextPopupStyle | null>(null);
  const popupStyle = popupDraft ?? savedPopupStyle;
  const savePopupStyle = () => {
    setNotice(null);
    try {
      saveContextPopupStyle(popupStyle);
      setPopupDraft(null);
      showSaveSuccessToast("上下文用量弹窗样式已保存。");
    } catch {
      setNotice({ kind: "error", message: "无法保存上下文用量弹窗样式。" });
    }
  };

  return (
    <section className="ai-settings ai-general-settings" aria-labelledby="ai-general-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="ai-general-heading">通用</h2>
          <p>配置消息发送、对话过程展示、上下文与项目终端。</p>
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
            <span className="ai-general-settings__card-icon" aria-hidden="true"><ListCollapse size={18} /></span>
            <div>
              <h3>对话过程展示方式</h3>
              <p>简洁模式在两段 Agent 正文之间用一行更新进度，展开可查看每次工具调用。</p>
            </div>
          </div>
        )}
      >
        <div className="ai-general-settings__row">
          <div className="ai-general-settings__field">
            <label htmlFor="ai-agent-process-display">展示方式</label>
            <Select value={display} onValueChange={value => {
              if (isAgentProcessDisplay(value)) setDisplayDraft(value === savedDisplay ? null : value);
            }}>
              <SelectTrigger id="ai-agent-process-display" className="w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="compact">简洁</SelectItem>
                <SelectItem value="detailed">详细</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <Button className="settings-action settings-action--primary" disabled={display === savedDisplay} onClick={saveDisplay}>
            <Save aria-hidden="true" size={15} />保存
          </Button>
        </div>
      </Card>

      <Card
        className="ai-general-settings__card"
        bodyStyle={{ padding: "var(--space-4)" }}
        header={<div className="ai-general-settings__card-heading">
          <span className="ai-general-settings__card-icon" aria-hidden="true"><ListOrdered size={18} /></span>
          <div><h3>Agent 执行期间的消息</h3>
            <p>排队消息将在本轮结束后依次发送。立即发送的消息会在 Agent 下一次请求模型时生效。</p></div>
        </div>}
      >
        <div className="ai-general-settings__row">
          <div className="ai-general-settings__field">
            <label htmlFor="ai-agent-message-delivery">发送方式</label>
            <Select value={delivery} onValueChange={value => {
              if (value === "queue" || value === "immediate") setDelivery(value);
            }}>
              <SelectTrigger id="ai-agent-message-delivery" className="w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="queue">默认排队</SelectItem>
                <SelectItem value="immediate">立即发送</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <Button className="settings-action settings-action--primary" disabled={delivery === savedDelivery} onClick={saveDelivery}>
            <Save aria-hidden="true" size={15} />保存
          </Button>
        </div>
      </Card>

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

      <Card
        className="ai-general-settings__card"
        bodyStyle={{ padding: "var(--space-4)" }}
        header={(
          <div className="ai-general-settings__card-heading">
            <span className="ai-general-settings__card-icon" aria-hidden="true"><Palette size={18} /></span>
            <div><h3>上下文窗口用量</h3></div>
          </div>
        )}
      >
        <div className="ai-general-settings__row">
          <div className="ai-general-settings__field">
            <label htmlFor="ai-context-popup-style">弹窗样式</label>
            <Select value={popupStyle} onValueChange={(value) => {
              if (isContextPopupStyle(value)) setPopupDraft(value === savedPopupStyle ? null : value);
            }}>
              <SelectTrigger id="ai-context-popup-style" className="w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="default">默认</SelectItem>
                <SelectItem value="colorful">多彩</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <Button className="settings-action settings-action--primary" disabled={popupStyle === savedPopupStyle} onClick={savePopupStyle}>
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
