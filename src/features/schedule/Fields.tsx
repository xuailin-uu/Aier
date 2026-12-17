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
import { initialRule, month, upcoming, week, weekday, type Item, type Repeat } from './model';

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
  ['day', '每天'],
  ['week', '每周'],
  ['month', '每月'],
  ['year', '每年'],
] as const;
const ends = [
  ['never', '永不结束'],
  ['count', '按次数'],
  ['date', '指定日期'],
] as const;
export function RepeatFields({
  item,
  error,
  change,
}: {
  item: Item;
  error: string;
  change: (r: Repeat) => void;
}) {
  const r = item.repeat;
  const [custom, setCustom] = useState(r.step !== 1 || ['month', 'year'].includes(r.freq));
  const update = (patch: Partial<Repeat>) => change({ ...r, ...patch });
  const setPreset = (next: string) => {
    setCustom(next === 'custom');
    if (next === 'once') return change(initialRule());
    const freq = next === 'custom' ? (r.freq && r.freq !== 'work' ? r.freq : 'day') : next;
    update({
      freq,
      step: next === 'custom' ? r.step : 1,
      days: freq === 'week' && r.days.length ? r.days : [weekday(item.start)],
      until: r.until || month(item.start, 1),
    });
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
              onChange={(freq) => update({ freq, days: r.days.length ? r.days : [weekday(item.start)] })}
            />
            <label>
              每{' '}
              <InputNumber
                aria-label="重复间隔"
                min={1}
                max={999}
                precision={0}
                value={r.step || null}
                onChange={(v) => update({ step: v ?? 0 })}
              />
              {{ day: '天', week: '周', month: '个月', year: '年' }[r.freq]}
            </label>
          </>
        )}
      </div>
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
                  min={1}
                  max={9999}
                  precision={0}
                  value={r.count || null}
                  onChange={(v) => update({ count: v ?? 0 })}
                />{' '}
                次
              </label>
            )}
          </div>
          <small>{error || '接下来　' + upcoming(item).join(' · ')}</small>
        </>
      )}
    </div>
  );
}
