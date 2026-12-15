import { X } from "lucide-react";
import { Dialog } from "radix-ui";
import { useState } from "react";
import {
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch, ToggleGroup, ToggleGroupItem,
} from "../../components/ui";
import type { AiModel, AiScheduleInput, AiScheduledTask, AiScheduleRule } from "../../lib/ipc/bindings";
import { ComposerParameterControls } from "./ComposerParameterControls";
import {
  activeExtraBodyControls, buildExtraBodySelections, effectiveExtraBodySelectedItemIds, type ExtraBodySelectionState,
} from "./extra-body-controls";
import { localDate, pad, weekdays } from "./schedule-rule";

export type ScheduleDefaults = {
  models: AiModel[];
  model: AiModel | null;
  parameters: ExtraBodySelectionState;
};
const repeat = { once: "仅一次", daily: "每天", workdays: "工作日", weekly: "每周", custom: "自定义" };
const intervals = { hourly: "每小时", daily: "每天", weekly: "每周", monthly: "每月", yearly: "每年" };

export function ScheduleDialog({ task, model, models, parameters, onSave, onClose, pending }: ScheduleDefaults & {
  task: AiScheduledTask | undefined;
  onSave: (input: AiScheduleInput) => void;
  onClose: () => void;
  pending: boolean;
}) {
  const input = task?.input;
  const initial = input?.rule;
  const [prompt, setPrompt] = useState(input?.prompt ?? "");
  const [mode, setMode] = useState<keyof typeof repeat>(
    !initial ? "daily" : initial.kind === "once" || initial.kind === "daily" || initial.kind === "workdays" || initial.kind === "weekly" ? initial.kind : "custom",
  );
  const [interval, setIntervalKind] = useState<keyof typeof intervals>(
    initial && initial.kind !== "once" && initial.kind !== "workdays" ? initial.kind : "hourly",
  );
  const [time, setTime] = useState(initial && "time" in initial ? initial.time : "09:00");
  const [date, setDate] = useState(initial?.kind === "once" ? initial.date : localDate(new Date()));
  const [minute, setMinute] = useState(initial?.kind === "hourly" ? initial.minute : 0);
  const [days, setDays] = useState(initial?.kind === "weekly" ? initial.weekdays : [new Date().getDay() || 7]);
  const [day, setDay] = useState(initial && "day" in initial ? initial.day : 1);
  const [month, setMonth] = useState(initial?.kind === "yearly" ? initial.month : 1);
  const [generation, setGeneration] = useState(input?.generation ?? {
    maxTokens: null, temperature: null, topP: null, frequencyPenalty: null, presencePenalty: null,
  });
  const [search, setSearch] = useState(input?.webSearch ?? false);
  const [modelId, setModelId] = useState(input?.modelConfigId ?? model?.id ?? "");
  const [choices, setChoices] = useState<ExtraBodySelectionState>(() => input
    ? Object.fromEntries(input.selections.map(item => [item.controlId, item.selectedItemIds])) : parameters);
  const selected = models.find(m => m.id === modelId);
  const controls = activeExtraBodyControls(selected?.config.extraBodyParameters ?? [], choices);
  const kind = mode === "custom" ? interval : mode;
  const rule: AiScheduleRule = kind === "once" ? { kind, date, time }
    : kind === "hourly" ? { kind, minute } : kind === "weekly" ? { kind, weekdays: days, time }
    : kind === "monthly" ? { kind, day, time } : kind === "yearly" ? { kind, month, day, time } : { kind, time };
  const issue = kind === "weekly" && !days.length ? "请至少选择一天"
    : kind === "yearly" && day > new Date(2000, month, 0).getDate() ? "该月份没有这一天"
    : kind === "once" && date && time && new Date(date + "T" + time) <= new Date() ? "请选择未来的时间" : "";
  const numberField = (label: string, value: number, set: (n: number) => void, start: number, count: number, unit: string) =>
    <div className="field-label">{label}
      <Select value={String(value)} onValueChange={v => set(Number(v))}>
        <SelectTrigger aria-label={label}><SelectValue /></SelectTrigger>
        <SelectContent>{Array.from({ length: count }, (_, i) => i + start).map(n =>
          <SelectItem key={n} value={String(n)}>{start ? n : pad(n)} {unit}</SelectItem>)}</SelectContent>
      </Select>
    </div>;
  return <Dialog.Root open onOpenChange={open => { if (!open && !pending) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content workspace-dialog ai-schedule-dialog">
        <form onSubmit={event => {
          event.preventDefault();
          if (pending || issue || !selected || !prompt.trim()) return;
          onSave({ generation, prompt: prompt.trim(), rule, modelConfigId: modelId, selections: buildExtraBodySelections(controls, choices), webSearch: search });
        }}>
          <div className="dialog-heading">
            <div><Dialog.Title>{task ? "编辑定时任务" : "添加定时任务"}</Dialog.Title>
              <Dialog.Description>按本机时间执行，结果保存在独立的 Agent 会话中。</Dialog.Description>
            </div>
            <Dialog.Close className="icon-button" disabled={pending} aria-label="关闭"><X size={16} /></Dialog.Close>
          </div>
          <label className="field-label">任务描述
            <textarea required rows={3} maxLength={4000} value={prompt} onChange={e => setPrompt(e.target.value)}
              placeholder="例如，查询最新 AI 新闻，整理成中文简报并附上来源" />
          </label>
          <div className="ai-schedule-fields">
            <div className="field-label">重复
              <Select value={mode} onValueChange={v => setMode(v as keyof typeof repeat)}>
                <SelectTrigger aria-label="重复"><SelectValue /></SelectTrigger>
                <SelectContent>{Object.entries(repeat).map(([key, text]) => <SelectItem key={key} value={key}>{text}</SelectItem>)}</SelectContent>
              </Select>
            </div>
            {mode === "custom" && <div className="field-label">频率
              <Select value={interval} onValueChange={v => setIntervalKind(v as keyof typeof intervals)}>
                <SelectTrigger aria-label="频率"><SelectValue /></SelectTrigger>
                <SelectContent>{Object.entries(intervals).map(([key, text]) => <SelectItem key={key} value={key}>{text}</SelectItem>)}</SelectContent>
              </Select>
            </div>}
            {kind === "once" && <label className="field-label">执行日期<input required type="date" value={date} min={localDate(new Date())} onChange={e => setDate(e.target.value)} /></label>}
            {kind === "yearly" && numberField("月份", month, setMonth, 1, 12, "月")}
            {(kind === "monthly" || kind === "yearly") && numberField("日期", day, setDay, 1, 31, "日")}
            {kind === "hourly" ? numberField("分钟", minute, setMinute, 0, 60, "分")
              : <label className="field-label">执行时间<input type="time" required value={time} onChange={e => setTime(e.target.value)} /></label>}
          </div>
          {kind === "weekly" && <ToggleGroup className="ai-schedule-days" type="multiple" aria-label="每周执行日"
            value={days.map(String)} onValueChange={v => setDays(v.map(Number).sort())}>
            {weekdays.map((text, i) => <ToggleGroupItem value={String(i + 1)} key={text}>{text}</ToggleGroupItem>)}
          </ToggleGroup>}
          {issue ? <p className="ai-schedule-error" role="alert">{issue}</p>
            : kind === "monthly" || kind === "yearly" ? <small>没有该日期时跳过该周期。</small>
            : kind === "workdays" ? <small>周一至周五执行，不区分节假日。</small> : null}
          <div className="field-label">执行模型
            <Select value={selected?.id ?? ""} onValueChange={id => {
              setModelId(id);
              setGeneration({ maxTokens: null, temperature: null, topP: null, frequencyPenalty: null, presencePenalty: null });
              setChoices(id === model?.id ? parameters : {});
            }}>
              <SelectTrigger aria-label="执行模型"><SelectValue placeholder={models.length ? "请重新选择模型" : "请先在设置中添加对话模型"} /></SelectTrigger>
              <SelectContent>{models.map(m => <SelectItem key={m.id} value={m.id}>{m.displayName} · {m.providerName}</SelectItem>)}</SelectContent>
            </Select>
          </div>
          <div className="ai-schedule-options">
            <ComposerParameterControls controls={controls}
              selectedItemIds={c => effectiveExtraBodySelectedItemIds(c, choices[c.controlId])}
              onChange={(id, items) => setChoices(old => ({ ...old, [id]: items }))} />
            <details>
              <summary>生成参数</summary>
              <div className="ai-schedule-fields">
                {([["temperature", "温度", 2, 0.01], ["topP", "Top P", 1, 0.01], ["maxTokens", "最大输出 Token", 1000000, 1]] as const).map(([key, label, max, step]) =>
                  <label className="field-label" key={key}>{label}
                    <input type="number" min={key === "maxTokens" ? 1 : 0} max={max} step={step}
                      placeholder={String(selected?.config.generation[key] ?? "模型默认")} value={generation[key] ?? ""}
                      onChange={e => {
                        const value = e.target.value;
                        setGeneration(old => ({ ...old, [key]: value === "" ? null : Number(value) }));
                      }} />
                  </label>)}
              </div>
            </details>
            <label>联网搜索<Switch checked={search} onCheckedChange={setSearch} aria-label="联网搜索" /></label>
          </div>
          <div className="dialog-actions">
            <Dialog.Close className="button button--secondary" disabled={pending}>取消</Dialog.Close>
            <button className="button button--primary" type="submit" disabled={!selected || !prompt.trim() || !!issue || pending}>
              {pending ? "保存中…" : task ? "保存" : "创建"}
            </button>
          </div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
