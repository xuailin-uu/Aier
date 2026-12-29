import { useSettingsResidency, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useState } from "react";
import { saveChatPreference, useChatPreferences, type ChatPreferences } from "../../stores/chat-preferences";
import { MemorySettings } from "./MemorySettings";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import {
  ElementButton as Button,
  Select,
  Switch,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  SettingsRow,
  SettingsNumberRow,
  SettingsGroup,
  showSaveSuccessToast,
} from "../../components/ui";
import {
  isAgentProcessDisplay,
  saveAgentProcessDisplay,
  useAgentProcessDisplay,
} from "../../stores/agent-process-display";
import { commands } from "../../lib/ipc/bindings";
import {
  isContextPopupStyle,
  saveContextPopupStyle,
  useContextPopupStyle,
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

import { saveAgentMessageDelivery, useAgentMessageDelivery } from "./agent-delivery-preference";

export const aiGeneralSettingsQueryKey = ["ai", "general-settings"] as const;

function changePreference(save: () => void) {
  try {
    save();
  } catch {
    toast.error("无法保存偏好设置，请重试。");
  }
}

export function AiGeneralSettingsPage() {
  const queryClient = useQueryClient();
  const visible = useWorkspaceVisible();
  const settingsQuery = useQuery({
    enabled: visible,
    queryKey: aiGeneralSettingsQueryKey,
    retry: false,
    queryFn: () => commandData(commands.getAiGeneralSettings()),
  });
  const toolchain = useQuery({
    queryKey: ["ai", "agent-toolchain"],
    queryFn: () => commandData(commands.probeAiAgentToolchain()),
    enabled: false,
    retry: false,
  });
  const [saving, setSaving] = useState(false);
  const [editingLimit, setEditingLimit] = useState(false);
  useSettingsResidency("/settings/ai/general",
    saving || toolchain.isFetching ? "pending" : editingLimit ? "dirty" : "clean", editingLimit);
  const display = useAgentProcessDisplay();
  const delivery = useAgentMessageDelivery();
  const preferences = useChatPreferences();
  const change = (patch: Partial<ChatPreferences>) => changePreference(() => saveChatPreference(patch));
  const [terminal, setTerminal] = useState(readProjectTerminalPreference);
  const popupStyle = useContextPopupStyle();
  const save = async (value: string) => {
    if (saving || !settingsQuery.data) return false;
    const maxTokens = parseContextCompressionMaxTokens(value);
    if (maxTokens === null) {
      toast.error(
        "请输入 " +
          MIN_CONTEXT_COMPRESSION_MAX_TOKENS +
          " 到 " +
          MAX_CONTEXT_COMPRESSION_MAX_TOKENS +
          " 之间的整数。",
      );
      return false;
    }
    if (maxTokens === settingsQuery.data?.contextCompressionMaxTokens) {
      return true;
    }
    setSaving(true);
    try {
      const settings = await commandData(
        commands.updateAiGeneralSettings({
          contextCompressionMaxTokens: maxTokens,
        }),
      );
      queryClient.setQueryData(aiGeneralSettingsQueryKey, settings);
      showSaveSuccessToast("AI 通用设置已保存。");
      return true;
    } catch (error) {
      toast.error(errorMessage(error));
      return false;
    } finally {
      setSaving(false);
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

      <SettingsGroup title="对话">
        <SettingsRow title="发送消息" description={preferences.sendKey === "enter"
          ? "按 Enter 发送，Shift + Enter 换行。" : "按 Ctrl + Enter 发送，Enter 换行。"}>
          <Select value={preferences.sendKey} onValueChange={value => {
            if (value === "enter" || value === "ctrlEnter") change({ sendKey: value });
          }}>
            <SelectTrigger aria-label="发送消息"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="enter">Enter</SelectItem>
              <SelectItem value="ctrlEnter">Ctrl + Enter</SelectItem>
            </SelectContent>
          </Select>
        </SettingsRow>
        <SettingsRow title="显示预测消息" description="使用当前模型根据最近对话和已启用的相关记忆预测下一条消息，会产生额外模型用量。按 Tab 填入，按 Esc 忽略。">
          <Switch aria-label="显示预测消息" checked={preferences.predictions}
            onCheckedChange={predictions => change({ predictions })} />
        </SettingsRow>
        <SettingsRow title="打开回复中的文件" description="单击蓝色下划线文件名时执行所选操作。右键可随时选择其他打开方式。">
          <Select value={preferences.fileTarget} onValueChange={value => {
            if (value === "preview" || value === "defaultApp" || value === "fileExplorer") change({ fileTarget: value });
          }}>
            <SelectTrigger aria-label="打开回复中的文件"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="preview">在右侧预览</SelectItem>
              <SelectItem value="defaultApp" title="Default app">在默认应用中打开</SelectItem>
              <SelectItem value="fileExplorer" title="File Explorer">在资源管理器中打开</SelectItem>
            </SelectContent>
          </Select>
        </SettingsRow>
        <SettingsRow title="打开回复中的网页" description="单击网页链接时，在右侧预览或使用系统默认浏览器。">
          <Select value={preferences.linkTarget} onValueChange={value => {
            if (value === "preview" || value === "browser") change({ linkTarget: value });
          }}>
            <SelectTrigger aria-label="打开回复中的网页"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="preview">在右侧预览</SelectItem>
              <SelectItem value="browser">在默认浏览器中打开</SelectItem>
            </SelectContent>
          </Select>
        </SettingsRow>
        <SettingsRow title="对话过程展示方式" description="简洁模式折叠已完成的执行过程。">
          <Select
            value={display}
            onValueChange={(value) => {
              if (isAgentProcessDisplay(value)) changePreference(() => saveAgentProcessDisplay(value));
            }}
          >
            <SelectTrigger id="ai-agent-process-display" aria-label="对话过程展示方式">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="compact">简洁</SelectItem>
              <SelectItem value="detailed">详细</SelectItem>
            </SelectContent>
          </Select>
        </SettingsRow>
        <SettingsRow title="Agent 执行期间的消息" description="选择新消息排队等待，或立即发送以引导执行。">
          <Select
            value={delivery}
            onValueChange={(value) => {
              if (value === "queue" || value === "immediate")
                changePreference(() => saveAgentMessageDelivery(value));
            }}
          >
            <SelectTrigger id="ai-agent-message-delivery" aria-label="Agent 执行期间的消息">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="queue">默认排队</SelectItem>
              <SelectItem value="immediate">立即发送</SelectItem>
            </SelectContent>
          </Select>
        </SettingsRow>
      </SettingsGroup>
      <SettingsGroup title="上下文">
        <SettingsRow title="显示上下文使用情况" description="在输入框旁查看当前聊天的用量和剩余空间。">
          <Switch aria-label="显示上下文使用情况" checked={preferences.showContext}
            onCheckedChange={showContext => change({ showContext })} />
        </SettingsRow>
        <SettingsRow title="上下文窗口用量" description="选择用量详情弹窗的显示样式。">
          <Select
            disabled={!preferences.showContext}
            value={popupStyle}
            onValueChange={(value) => {
              if (isContextPopupStyle(value)) changePreference(() => saveContextPopupStyle(value));
            }}
          >
            <SelectTrigger id="ai-context-popup-style" aria-label="上下文窗口用量">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="default">默认</SelectItem>
              <SelectItem value="colorful">多彩</SelectItem>
            </SelectContent>
          </Select>
        </SettingsRow>
        {settingsQuery.data ? (
          <SettingsNumberRow
            title="压缩摘要最大输出 Tokens"
            description="默认 8000，受模型上下文窗口限制。接近上限时自动压缩，也可输入 /压缩 主动执行。"
            value={settingsQuery.data.contextCompressionMaxTokens}
            disabled={saving}
            min={MIN_CONTEXT_COMPRESSION_MAX_TOKENS}
            max={MAX_CONTEXT_COMPRESSION_MAX_TOKENS}
            onDraftChange={setEditingLimit}
            onCommit={save}
          />
        ) : (
          <SettingsRow title="压缩摘要最大输出 Tokens">
            {settingsQuery.isError ? (
              <>
                <span role="alert">
                  {/not allowed|not found|denied|permissions/i.test(errorMessage(settingsQuery.error))
                    ? "当前桌面版本无法读取 AI 通用设置，请更新并重启工具箱。"
                    : "读取失败，" + errorMessage(settingsQuery.error)}
                </span>
                <Button className="settings-action" size="small" disabled={settingsQuery.isFetching} onClick={() => void settingsQuery.refetch()}>
                  {settingsQuery.isFetching ? "正在读取…" : "重试"}
                </Button>
              </>
            ) : (
              <span role="status">正在读取…</span>
            )}
          </SettingsRow>
        )}
      </SettingsGroup>
      <MemorySettings />
      <SettingsGroup title="Agent 执行环境">
        <SettingsRow title="WSL 工具检测" description="检查 Bash、Node.js、Python 和 WSL 沙盒依赖。">
          <Button className="settings-action" size="small" disabled={toolchain.isFetching} onClick={() => void toolchain.refetch()}>
            {toolchain.isFetching ? "正在检测…" : "检测"}
          </Button>
        </SettingsRow>
        {toolchain.data && (
          <>
            <SettingsRow title="Bash"><span role="status">{toolchain.data.bash ?? "缺失"}</span></SettingsRow>
            <SettingsRow title="Node.js"><span role="status">{toolchain.data.node ?? "缺失"}</span></SettingsRow>
            <SettingsRow title="Python"><span role="status">{toolchain.data.python ?? "缺失"}</span></SettingsRow>
            <SettingsRow title="WSL 沙盒">
              <span role="status">{toolchain.data.sandboxReady ? "依赖就绪" : "缺少 bubblewrap、systemd 或 cgroup v2"}</span>
            </SettingsRow>
          </>
        )}
        {toolchain.isError && (
          <SettingsRow title="检测结果"><span role="alert">{errorMessage(toolchain.error)}</span></SettingsRow>
        )}
      </SettingsGroup>
      <SettingsGroup title="项目">
        <SettingsRow title="项目终端" description="选择新建终端时使用的 Shell。">
          <Select
            value={terminal}
            onValueChange={(value) => {
              if (isProjectTerminalPreference(value))
                changePreference(() => {
                  saveProjectTerminalPreference(value);
                  setTerminal(value);
                });
            }}
          >
            <SelectTrigger id="ai-project-terminal-shell" aria-label="项目终端">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {projectTerminalOptions.map(({ value, label }) => (
                <SelectItem key={value} value={value}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </SettingsRow>
      </SettingsGroup>
    </section>
  );
}
