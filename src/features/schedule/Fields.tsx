import { useState } from 'react';
import DatePicker from 'antd/es/date-picker';
import TimePicker from 'antd/es/time-picker';
import InputNumber from 'antd/es/input-number';
import zhCN from 'antd/es/date-picker/locale/zh_CN';
import dayjs from 'dayjs';
import 'dayjs/locale/zh-cn';
import { RefreshCw } from 'lucide-react';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  ToggleGroup,
  ToggleGroupItem,
} from '../../components/ui';
import { initialRule, month, pad, upcoming, week, weekday, type Item, type Repeat } from './model';

export function ScheduleSelect({
  label,
  value,
  options,
  onChange,
  caption,
}: {
  label: string;
  value: string;
  options: readonly (readonly [string, string])[];
  onChange: (v: string) => void;
  caption?: string;
}) {
  return (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger aria-label={label} className="schedule-select">
        {caption ?? <SelectValue />}
      </SelectTrigger>
      <SelectContent>
        {options.map(([id, name]) => (
          <SelectItem value={id} key={id}>
            {name}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

const container = (trigger: HTMLElement) => trigger.closest<HTMLElement>('[role="dialog"]') ?? document.body;
type PickerProps = { label: string; value: string; onChange: (s: string) => void };
export function ScheduleDate({
  label,
  value,
  onChange,
  min,
  dismiss,
}: PickerProps & { min?: string; dismiss?: () => void }) {
  return (
    <DatePicker
      onOpenChange={(open) => {
        if (!open) dismiss?.();
      }}
      aria-label={label}
      locale={zhCN}
      format="YYYY-MM-DD"
      allowClear={false}
      minDate={dayjs(min || '1900-01-01')}
      maxDate={dayjs('9998-12-31')}
      value={value ? dayjs(value) : null}
      getPopupContainer={container}
      onChange={(v) => {
        if (v) onChange(v.format('YYYY-MM-DD'));
      }}
    />
  );
}
export function ScheduleTime({ label, value, onChange }: PickerProps) {
  return (
    <TimePicker
      aria-label={label}
      locale={zhCN}
      format="HH:mm"
      allowClear={false}
      value={dayjs('2000-01-01T' + value)}
      needConfirm={false}
      showNow={false}
      getPopupContainer={container}
      onChange={(v) => {
        if (v) onChange(v.format('HH:mm'));
      }}
    />
  );
}

const presets = [
  ['once', '仅一次'],
  ['day', '每天'],
  ['work', '工作日'],
  ['week', '每周'],
  ['custom', '自定义'],
] as const;
const frequencies = [
  ['hour', '每小时'],
  ['day', '每天'],
  ['week', '每周'],
  ['month', '每月'],
  ['year', '每年'],
] as const;
const numbers = (first: number, count: number, unit: string) =>
  Array.from({ length: count }, (_, i) => [String(first + i), (first ? first + i : pad(i)) + ' ' + unit] as const);
const minutes = numbers(0, 60, '分');
const months = numbers(1, 12, '月');
const dates = numbers(1, 31, '日');
const ends = [
  ['never', '永不结束'],
  ['count', '按次数'],
  ['date', '指定日期'],
] as const;
export function RepeatFields({
  item,
  error,
  change,
  changeMinute,
}: {
  item: Item;
  error: string;
  change: (r: Repeat) => void;
  changeMinute: (minute: number) => void;
}) {
  const r = item.repeat;
  const [custom, setCustom] = useState(r.step !== 1 || ['hour', 'month', 'year'].includes(r.freq));
  const update = (patch: Partial<Repeat>) => change({ ...r, ...patch });
  const setFrequency = (freq: string, step: number) => {
    const { month: oldMonth, day: oldDay, ...base } = r;
    change({
      ...base, freq, step,
      days: freq === 'week' && r.freq === 'week' ? r.days : [weekday(item.start)],
      until: r.until || month(item.start, 1),
      ...(freq === 'year' && oldMonth !== undefined ? { month: oldMonth } : {}),
      ...(['month', 'year'].includes(freq) && oldDay !== undefined ? { day: oldDay } : {}),
    });
  };
  const setPreset = (next: string) => {
    setCustom(next === 'custom');
    if (next === 'once') return change(initialRule());
    const freq = next === 'custom' ? (r.freq && r.freq !== 'work' ? r.freq : 'day') : next;
    setFrequency(freq, next === 'custom' ? r.step : 1);
  };
  return (
    <div className="schedule-repeat">
      <div className="field">
        <span>
          <RefreshCw />
          重复
        </span>
        <ScheduleSelect
          label="重复"
          value={custom ? 'custom' : r.freq || 'once'}
          options={presets}
          onChange={setPreset}
        />
        {custom && (
          <>
            <ScheduleSelect
              label="频率"
              value={r.freq}
              options={frequencies}
              onChange={(freq) => setFrequency(freq, r.step)}
            />
            <label>
              每{' '}
              <InputNumber
                aria-label="重复间隔"
                value={r.step || null}
                onChange={(v) => update({ step: v ?? 0 })}
              />
              {{ hour: '小时', day: '天', week: '周', month: '个月', year: '年' }[r.freq]}
            </label>
          </>
        )}
      </div>
      {r.freq === 'hour' && !item.all && (
        <div className="field">
          <span>分钟</span>
          <ScheduleSelect
            label="分钟"
            value={String(Number(item.from.slice(3)))}
            options={minutes}
            onChange={(v) => changeMinute(Number(v))}
          />
          <small>与开始时间同步，保留时长</small>
        </div>
      )}
      {(r.freq === 'month' || r.freq === 'year') && (
        <div className="field">
          <span>{r.freq === 'year' ? '月份与日期' : '日期'}</span>
          {r.freq === 'year' && (
            <ScheduleSelect
              label="月份"
              value={String(r.month ?? Number(item.start.slice(5, 7)))}
              options={months}
              onChange={(v) => update({ month: Number(v) })}
            />
          )}
          <ScheduleSelect
            label="日期"
            value={String(r.day ?? Number(item.start.slice(-2)))}
            options={dates}
            onChange={(v) => update({ day: Number(v) })}
          />
        </div>
      )}
      {r.freq === 'work' && <small>周一至周五重复，不区分节假日。</small>}
      {['month', 'year'].includes(r.freq) && <small>没有该日期时跳过该周期。</small>}
      {r.freq === 'week' && (
        <ToggleGroup
          className="schedule-days"
          type="multiple"
          aria-label="每周重复日"
          value={r.days.map(String)}
          onValueChange={(v) => update({ days: v.map(Number).sort() })}
        >
          {week.map((d, i) => (
            <ToggleGroupItem value={String(i)} key={d}>
              周{d}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      )}
      {r.freq && (
        <>
          <div className="field">
            <span>结束条件</span>
            <ScheduleSelect
              label="结束条件"
              value={r.end}
              options={ends}
              onChange={(end) => update({ end })}
            />
            {r.end === 'date' && (
              <ScheduleDate
                label="重复截止日"
                min={item.start}
                value={r.until}
                onChange={(until) => update({ until })}
              />
            )}
            {r.end === 'count' && (
              <label>
                <InputNumber
                  aria-label="重复次数"
                  value={r.count || null}
                  onChange={(v) => update({ count: v ?? 0 })}
                />{' '}
                次
              </label>
            )}
          </div>
          {error ? <small role="alert">{error}</small> : (
            <small>接下来　{upcoming(item).map((d) => d.replace('T', ' ')).join(' · ')}</small>
          )}
        </>
      )}
    </div>
  );
}
