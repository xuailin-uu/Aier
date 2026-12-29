import { runWorkspaceOperation, useSettingsResidency, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FileText, Plus, Trash2 } from "lucide-react";
import { toast } from "sonner";
import {
  ConfirmDialog, ElementButton as Button, Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
  SettingsEditor, SettingsEntry, SettingsGroup, SettingsRow, Switch, showSaveSuccessToast,
} from "../../components/ui";
import { commands, type AgentEnvironmentEntry, type AiAgentSettings } from "../../lib/ipc/bindings";
import { useAgentPreferences } from "../../stores/agent-preferences";
import { AiCommandError, commandData, errorMessage } from "./ipc";
import { AgentModelSelector } from "./AgentModelSelector";
import { AgentParameterEditor, parameterSummary } from "./AgentParameterEditor";
import { aiModelQueryKey } from "./queries";

const settingsKey = ["ai", "agent-settings"] as const;
const tiers = [
  ["lightModelId", "轻量模型", "查找文件、提取事实等简短任务。"],
  ["standardModelId", "标准模型", "资料比较、结果验证和常规分析。"],
  ["advancedModelId", "高级模型", "架构设计、根因分析和大批量综合任务。"],
] as const;

type Editor =
  | { kind: "model"; key: typeof tiers[number][0] }
  | { kind: "parameters" }
  | { kind: "instructions"; text: string }
  | { kind: "environment"; rows: AgentEnvironmentEntry[] };
const environmentPresets: AgentEnvironmentEntry[] = [
  { key: "TRACE_TO_LANGSMITH", value: "false", description: "false 关闭本轮跟踪，true 沿用宿主跟踪配置" },
  { key: "LC_ALL", value: "C.UTF-8", description: "WSL 命令的语言与编码" },
  { key: "PYTHONDONTWRITEBYTECODE", value: "1", description: "禁止 Python 写入字节码缓存" },
  { key: "PYTEST_ADDOPTS", value: "-o cache_dir=/tmp/cache/pytest", description: "pytest 默认选项" },
];
const emptyRow = (): AgentEnvironmentEntry => ({ key: "", value: "", description: "" });

export function AiAgentSettingsPage() {
  const client = useQueryClient();
  const visible = useWorkspaceVisible();
  const settings = useQuery({
    enabled: visible,
    queryKey: settingsKey, retry: false, gcTime: 0,
    queryFn: () => commandData(commands.getAiAgentSettings()),
  });
  const models = useQuery({
    enabled: visible,
    queryKey: aiModelQueryKey, retry: false,
    queryFn: () => commandData(commands.listAiModels()),
  });
  const choices = models.data?.filter(model => model.purpose === "chat") ?? [];
  const permission = useAgentPreferences(state => state.commandPermission);
  const setPermission = useAgentPreferences(state => state.setCommandPermission);
  const [editor, setEditor] = useState<Editor | null>(null);
  const [resetting, setResetting] = useState(false);
  const save = useMutation({
    mutationFn: (request: AiAgentSettings) => commandData(commands.saveAiAgentSettings(request)),
    onSuccess(data) {
      client.setQueryData(settingsKey, data);
      setEditor(null);
      setResetting(false);
      showSaveSuccessToast("智能体配置已保存");
    },
    onError(error) { toast.error(errorMessage(error)); },
    gcTime: 0,
  });
  const persist = (request: AiAgentSettings) => runWorkspaceOperation("/settings/ai/agent",
    () => save.mutateAsync(request)).catch(() => undefined);
  const data = settings.data;
  const busy = save.isPending;
  useSettingsResidency("/settings/ai/agent", busy ? "pending" : editor?.kind === "model" ? "selecting" : editor || resetting ? "dirty" : "clean");
  const canReset = !data && settings.error instanceof AiCommandError
    && ["ai.agent_settings_unreadable", "ai.invalid_agent_settings", "storage.unprotect_failed"].includes(settings.error.detail.code);
  const update = (patch: Partial<AiAgentSettings>) => {
    if (!data || busy) return;
    const next = { ...data, ...patch };
    if (models.isSuccess) {
      for (const [key] of tiers) {
        if (!choices.some(model => model.id === next[key])) next[key] = null;
      }
    }
    void persist(next);
  };

  return (
    <section className="ai-settings ai-agent-settings" aria-labelledby="ai-agent-heading"
      aria-busy={settings.isPending || models.isPending}>
      <header className="settings-section-heading">
        <div>
          <h2 id="ai-agent-heading">智能体配置</h2>
          <p>配置从下一次执行开始生效。正在运行的任务保留原有设置。</p>
        </div>
      </header>
      <SettingsGroup title="执行">
        <SettingsRow title="Agent 执行权限" description={permission === "fullAccess"
          ? "风险操作将跳过手动审批。此设置与对话框同步。" : "执行风险操作前先询问。此设置与对话框同步。"}>
          <Select value={permission} onValueChange={value => {
            if (value === "askApproval" || value === "fullAccess") setPermission(value);
          }}>
            <SelectTrigger aria-label="Agent 执行权限"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="askApproval">帮我批准</SelectItem>
              <SelectItem value="fullAccess">完全访问</SelectItem>
            </SelectContent>
          </Select>
        </SettingsRow>
        {data && <SettingsRow title="自动使用交互式界面"
          description="Agent 根据回复内容决定是否展示选项、表单等交互组件。">
          <Switch aria-label="自动使用交互式界面" checked={data.renderUiEnabled ?? false}
            disabled={busy} onCheckedChange={renderUiEnabled => void persist({ ...data, renderUiEnabled })} />
        </SettingsRow>}
        {data && <SettingsRow title="Agent 运行参数" description={parameterSummary(data.parameters)}>
          <Button disabled={busy} className="settings-action settings-action--quiet"
            onClick={() => setEditor({ kind: "parameters" })}>配置参数</Button>
        </SettingsRow>}
        {data && (
          <SettingsEntry icon={<FileText size={18} />} name="用户级指令 · AGENT.md"
            detail={data.instructions.trim() || "为所有项目和子智能体设置通用指令。"}
            disabled={busy} onEdit={() => setEditor({ kind: "instructions", text: data.instructions })} />
        )}
      </SettingsGroup>
      {settings.isError && <SettingsRow title="读取智能体配置失败" description={errorMessage(settings.error)}>
        {canReset && <Button className="settings-action" size="small" disabled={busy || settings.isFetching} onClick={() => setResetting(true)}>恢复默认</Button>}
        <Button className="settings-action" size="small" disabled={busy || settings.isFetching} onClick={() => void settings.refetch()}>重试</Button>
      </SettingsRow>}
      {canReset && <ConfirmDialog contentClassName="settings-confirm" open={resetting} title="恢复智能体默认配置？"
        description="将覆盖无法读取的配置，清空用户级指令、运行参数改动、环境变量和协作模型选择，并关闭自动使用交互式界面。执行权限和通用设置保持不变。"
        confirmLabel="恢复默认" pending={busy} onOpenChange={setResetting}
        onConfirm={async () => {
          await persist({ instructions: "", environment: [], lightModelId: null,
            standardModelId: null, advancedModelId: null, renderUiEnabled: false });
        }} />}
      {settings.isPending && <p role="status">正在读取智能体配置…</p>}
      {data && <>
        <SettingsGroup title="协作模型">
          <p className="agent-settings-hint">按任务类型、难度和工作量选择协作模型，未设置的级别沿用主模型。所选供应商会收到子任务内容。</p>
          {models.isError && <SettingsRow title="读取模型池失败" description={errorMessage(models.error)}>
            <Button className="settings-action" size="small" onClick={() => void models.refetch()}>重试</Button>
          </SettingsRow>}
          {tiers.map(([key, title, hint]) => {
            const missing = models.isSuccess && data[key] && !choices.some(model => model.id === data[key]);
            return (
              <SettingsRow key={key} title={title} description={missing ? "原模型已失效，当前沿用主模型。" : hint}>
                <AgentModelSelector
                  title={title}
                  models={choices}
                  value={missing ? null : data[key]}
                  open={editor?.kind === "model" && editor.key === key}
                  disabled={busy || !models.isSuccess}
                  onOpenChange={open => {
                    if (!busy) setEditor(open ? { kind: "model", key } : null);
                  }}
                  onSelect={value => update({ [key]: value })}
                />
              </SettingsRow>
            );
          })}
        </SettingsGroup>
        <SettingsGroup title="命令环境变量">
          <SettingsRow title="任务环境变量" description="仅用于 Agent 执行的命令，不修改系统环境。请勿填写密钥、密码或令牌。">
            <Button className="settings-action settings-action--quiet" disabled={busy}
              onClick={() => setEditor({ kind: "environment", rows: data.environment.length ? data.environment : [emptyRow()] })}>
              {data.environment.length ? "配置" : "添加变量"}
            </Button>
          </SettingsRow>
          {data.environment.map(row => <SettingsRow key={row.key} title={row.key} description={row.description}>
            <code title={row.value}>{row.value || "（空值）"}</code>
          </SettingsRow>)}
        </SettingsGroup>
      </>}
      {editor?.kind === "parameters" && data && <AgentParameterEditor
        values={data.parameters ?? {}} busy={busy}
        onClose={() => setEditor(null)} onSave={parameters => update({ parameters })} />}
      {(editor?.kind === "environment" || editor?.kind === "instructions") && (
        <SettingsEditor busy={busy} onClose={() => setEditor(null)} className="agent-settings-editor"
          title={editor.kind === "instructions" ? "用户级指令 · AGENT.md" : "任务环境变量"}
          description={editor.kind === "instructions"
            ? "随主任务和子任务一同发送，优先于项目约定。当前请求和宿主权限仍然有效。留空可清除。"
            : "最多 32 项。键名不区分大小写，描述仅供本机查看。不要填写凭据或覆盖系统路径。"}
          footer={
            <div className="dialog-actions">
              <Button className="settings-action settings-action--quiet" disabled={busy} onClick={() => setEditor(null)}>取消</Button>
              <Button className="settings-action settings-action--primary" loading={busy} disabled={busy}
                onClick={() => update(editor.kind === "instructions"
                  ? { instructions: editor.text.trim() }
                  : { environment: editor.rows.map(item => ({ ...item, key: item.key.trim() })) })}>保存</Button>
            </div>
          }
        >
          {editor.kind === "instructions" ? (
            <label className="field-label">指令内容
              <textarea className="settings-field-control" maxLength={8192} rows={10}
                placeholder="例如，使用中文回复，修改代码后说明验证结果。"
                value={editor.text} onChange={e => setEditor({ ...editor, text: e.target.value })} />
              <small>{editor.text.length} / 8192</small>
            </label>
          ) : <>
            {editor.rows.map((row, index) => (
              <div className="agent-settings-variable" key={index}>
                {(["key", "value", "description"] as const).map((field, column) => {
                  const label = ["键", "值", "描述"][column];
                  return <label className="field-label" key={field}>{label}
                    <input className="settings-field-control" value={row[field]} autoComplete="off" spellCheck={false}
                      aria-label={label + " " + (index + 1)} maxLength={[64, 1024, 256][column]}
                      placeholder={["例如 CI", "true", "可选"][column]}
                      onChange={event => setEditor({ ...editor, rows: editor.rows.map((item, i) =>
                        i === index ? { ...item, [field]: event.target.value } : item) })} />
                  </label>;
                })}
                <button type="button" className="el-button settings-action settings-action--delete settings-action--icon"
                  aria-label={"移除变量 " + (index + 1)} title="移除变量"
                  onClick={() => setEditor({ ...editor, rows: editor.rows.filter((_, i) => i !== index) })}>
                  <Trash2 aria-hidden="true" size={15} />
                </button>
              </div>
            ))}
            <div className="agent-settings-add">
              <Button className="settings-action settings-action--primary" disabled={editor.rows.length >= 32}
                onClick={() => setEditor({ ...editor, rows: [...editor.rows, emptyRow()] })}>
                <Plus size={14} /> 添加变量
              </Button>
              <Select value="" disabled={editor.rows.length >= 32} onValueChange={key => {
                const preset = environmentPresets.find(row => row.key === key);
                if (!preset) return;
                const rows = editor.rows.filter(row => row.key || row.value || row.description);
                setEditor({ ...editor, rows: [...rows, preset] });
              }}>
                <SelectTrigger aria-label="从常用变量添加"><SelectValue placeholder="从常用变量添加" /></SelectTrigger>
                <SelectContent>
                  {environmentPresets.map(row => <SelectItem key={row.key} value={row.key}
                    disabled={editor.rows.some(item => item.key.trim().toUpperCase() === row.key)}>{row.key}</SelectItem>)}
                </SelectContent>
              </Select>
            </div>
          </>}
        </SettingsEditor>
      )}
    </section>
  );
}
