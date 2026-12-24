import { useState } from "react";
import { RotateCcw } from "lucide-react";
import {
  ElementButton as Button, SettingsEditor, SettingsGroup, SettingsRow,
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from "../../components/ui";
import type { AiAgentSettings } from "../../lib/ipc/bindings";
import catalog from "../../../agent-runtime/src/runtime-parameters.json";

type Values = NonNullable<AiAgentSettings["parameters"]>;
const entries = Object.entries(catalog);
const groups = [...new Set(entries.map(([, spec]) => spec.group))];
const availableEntries = (values: Values) => entries.filter(([key, spec]) =>
  !("legacy" in spec && spec.legacy) || values[key] !== undefined);

export function parameterSummary(values: Values = {}) {
  const count = values.MAX_SUBAGENTS;
  const parallel = Math.min(count ?? Infinity, values.MAX_PARALLEL_SUBAGENTS ?? catalog.MAX_PARALLEL_SUBAGENTS.default);
  const timeout = values.MODEL_TIMEOUT_S ?? catalog.MODEL_TIMEOUT_S.default;
  const task = values.TASK_TIMEOUT_S;
  return [task ? "整轮 " + task + " 秒" : "整轮不限时", "模型请求 " + timeout + " 秒",
    count === 0 ? "已关闭委派" : (count === undefined ? "子任务总数不限" : "每轮最多 " + count + " 个子任务") + "，并行 " + parallel + " 个",
    "共 " + availableEntries(values).length + " 个参数"].join(" · ");
}

export function parseParameters(draft: Record<string, string>) {
  const values: Values = {};
  const errors: Record<string, string> = {};
  for (const [key, spec] of entries) {
    const raw = draft[key];
    if (raw === undefined || raw === "") continue;
    const number = Number(raw);
    if (!/^\d+$/.test(raw) || number < spec.min || number > spec.max) {
      errors[key] = spec.title + "须为 " + spec.min + " 到 " + spec.max + " 之间的整数";
    } else values[key] = number;
  }
  if ((values.ADVANCED_TASK_CHARS ?? Infinity) < (values.STANDARD_TASK_CHARS ?? 0)) {
    errors.ADVANCED_TASK_CHARS ??= "高级模型长度阈值不能小于标准模型";
  }
  return { values, errors };
}

export function AgentParameterEditor({ values, busy, onClose, onSave }: {
  values: Values;
  busy: boolean;
  onClose: () => void;
  onSave: (next: Values) => void;
}) {
  const [draft, setDraft] = useState<Record<string, string>>(() =>
    Object.fromEntries(Object.entries(values).map(([key, value]) => [key, String(value)])));
  const [search, setSearch] = useState("");
  const [category, setCategory] = useState("all");
  const query = search.trim().toLowerCase();
  const parsed = parseParameters(draft);
  const error = Object.values(parsed.errors)[0];
  const candidates = availableEntries(values);
  const visible = candidates.filter(([key, spec]) =>
    (category === "all" || category === spec.group || (category === "changed" && values[key] !== undefined))
      && [key, spec.title, spec.description, spec.group].some(text => text.toLowerCase().includes(query)));
  const change = (key: string, value: string) => setDraft(previous => ({ ...previous, [key]: value }));
  const reset = (key: string) => setDraft(previous => {
    const next = { ...previous };
    delete next[key];
    return next;
  });

  return (
    <SettingsEditor busy={busy} onClose={onClose} className="agent-settings-editor agent-parameters"
      title="Agent 运行参数" description="修改数值后保存，从下一次执行开始生效。恢复默认仅修改草稿。"
      footer={
        <div className="dialog-actions">
          {error && <span role="alert">{error}</span>}
          <Button className="settings-action settings-action--quiet" disabled={busy} onClick={onClose}>取消</Button>
          <Button className="settings-action settings-action--primary" disabled={busy || !!error} loading={busy}
            onClick={() => onSave(parsed.values)}>保存</Button>
        </div>
      }
    >
      <div className="agent-parameters__filter">
        <input className="settings-field-control" type="search" aria-label="搜索运行参数"
          placeholder="搜索名称、参数键或说明" value={search} onChange={event => setSearch(event.target.value)} />
        <Select value={category} onValueChange={setCategory} disabled={busy}>
          <SelectTrigger aria-label="运行参数分类"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="all">全部参数（{candidates.length}）</SelectItem>
            <SelectItem value="changed">已保存的自定义项</SelectItem>
            {groups.map(group => <SelectItem key={group} value={group}>{group}</SelectItem>)}
          </SelectContent>
        </Select>
        <Button className="settings-action settings-action--quiet" disabled={busy || !Object.keys(draft).length}
          onClick={() => setDraft({})}>全部恢复默认</Button>
      </div>
      <div className="agent-parameters__list" key={category + ":" + query}>
        {!visible.length && <p role="status">当前筛选条件下没有参数。</p>}
        {groups.map(group => {
          const rows = visible.filter(([, spec]) => spec.group === group);
          if (!rows.length) return null;
          return <SettingsGroup title={group} key={group}>
            {rows.map(([key, spec]) => {
              const defaultValue = String(spec.default ?? "");
              const value = draft[key] ?? defaultValue;
              return <SettingsRow title={spec.title} key={key}
                description={<span id={"parameter-" + key}><code>{key}</code>{spec.description}
                  <span>默认 {spec.default ?? "未设置"} · 范围 {spec.min}–{spec.max} {spec.unit}</span></span>}>
                <input className="settings-field-control" type="number" inputMode="numeric"
                  aria-label={spec.title} aria-describedby={"parameter-" + key} aria-invalid={!!parsed.errors[key]}
                  value={value} min={spec.min} max={spec.max} step={1}
                  onChange={event => change(key, event.target.value)} />
                <button type="button" className="settings-icon" title="恢复默认" aria-label={"重置" + spec.title}
                  disabled={busy || draft[key] === undefined} onClick={() => reset(key)}>
                  <RotateCcw size={15} aria-hidden="true" />
                </button>
              </SettingsRow>;
            })}
          </SettingsGroup>;
        })}
      </div>
    </SettingsEditor>
  );
}
