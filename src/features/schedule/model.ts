import { RRule } from 'rrule';
export type Group = { id: string; name: string; color: string; pin: boolean };
export type Repeat = {
  freq: string;
  day?: number | undefined;
  month?: number | undefined;
  step: number;
  days: number[];
  end: string;
  until: string;
  count: number;
};
export type Slot = {
  start: string;
  end: string;
  from: string;
  to: string;
  all: boolean;
  task: boolean;
  // Keep the timed duration when parking a meeting in the all-day row.
  savedMinutes?: number | undefined;
  fromEvent?: boolean | undefined;
};
export type Item = Slot & {
  overrides?: Record<string, Slot> | undefined;
  id: string;
  title: string;
  group: string;
  body: string;
  priority: number;
  parent: string;
  pin: boolean;
  repeat: Repeat;
  done: string[];
  skip: string[];
  doing: string[];
  lanes?: Record<string, string> | undefined;
  color: string;
};
export type Batch = { id: string; items: Item[]; at: string };
export type BoardColumn = { id: string; name: string; color: string };
export type BoardSettings = { mode: 'status' | 'priority'; columns: BoardColumn[] };
export const colors = ['blue', 'cyan', 'green', 'purple', 'rose', 'amber'].map(
  (c) => 'var(--decorative-' + c + ')',
);
export const defaultBoard: BoardSettings = {
  mode: 'status',
  columns: [
    { id: 'todo', name: '待办', color: colors[3]! },
    { id: 'doing', name: '进行中', color: colors[1]! },
    { id: 'done', name: '已完成', color: colors[2]! },
  ],
};
export type Data = { board?: BoardSettings | undefined; groups: Group[]; items: Item[]; trash: Batch[] };
export type Occ = {
  item: Item;
  slot: Slot;
  date: string;
  last: string;
  key: string;
  status: number;
  doing: boolean;
};
// Use the occurrence, since a single date can be moved out of its series.
export const allDayTask = (o: Occ) => !!o.date && o.slot.task && o.slot.all;
export const colorNames = ['蓝色', '青色', '绿色', '紫色', '玫红', '琥珀'];
export const itemColor = (db: Data, a: Item) =>
  a.color || db.groups.find((g) => g.id === a.group)?.color || colors[0]!;
export const flags = ['var(--split-pane-muted-foreground)', colors[0]!, colors[5]!, colors[4]!];
export const tabs = ['待完成', '已完成', '已逾期'];
export const week = ['一', '二', '三', '四', '五', '六', '日'];
export const views = ['日', '周', '月', '日程', '看板'];
export const uid = () => crypto.randomUUID();
export const pad = (n: number) => String(n).padStart(2, '0');
export const ymd = (d: Date) => d.getFullYear() + '-' + pad(d.getMonth() + 1) + '-' + pad(d.getDate());
export const today = () => ymd(new Date());
export const local = (s: string) => new Date(s + 'T12:00:00');
export const shift = (s: string, n: number) => {
  const d = local(s);
  d.setDate(d.getDate() + n);
  return ymd(d);
};
export const weekday = (s: string) => (local(s).getDay() + 6) % 7;
export const monday = (s: string) => shift(s, -weekday(s));
export function month(s: string, n: number) {
  const d = local(s);
  const day = d.getDate();
  d.setDate(1);
  d.setMonth(d.getMonth() + n + 1, 0);
  d.setDate(Math.min(day, d.getDate()));
  return ymd(d);
}
export const diff = (a: string, b: string) => Math.round((Date.parse(a) - Date.parse(b)) / 86400000);
export const mins = (t: string) => Number(t.slice(0, 2)) * 60 + Number(t.slice(3));
export const time = (m: number) => pad(Math.floor(m / 60) % 24) + ':' + pad(m % 60);
export const initialRule = (): Repeat => ({
  freq: '',
  step: 1,
  days: [],
  end: 'never',
  until: '',
  count: 10,
});
export function make(group: string, start: string, task = true): Item {
  return {
    id: uid(),
    group,
    task,
    title: '',
    body: '',
    priority: 0,
    parent: '',
    pin: false,
    start,
    end: start,
    all: task,
    from: '09:00',
    to: '10:00',
    repeat: initialRule(),
    done: [],
    skip: [],
    doing: [],
    color: '',
  };
}
export function createSchedule(): Data {
  const palette = [0, 1, 3, 2];
  return {
    groups: ['工作项目', '个人生活', '学习成长', '健康运动'].map((name, index) => ({
      id: `default-${index}`,
      name,
      color: colors[palette[index]!]!,
      pin: false,
    })),
    items: [],
    trash: [],
  };
}
export const descendants = (items: Item[], id: string): Item[] =>
  items.filter((t) => t.parent === id).flatMap((t) => [t, ...descendants(items, t.id)]);
export function level(items: Item[], id: string): number {
  const parent = items.find((a) => a.id === id)?.parent;
  return parent ? level(items, parent) + 1 : 1;
}
export function height(items: Item[], id: string): number {
  return 1 + Math.max(0, ...items.filter((t) => t.parent === id).map((t) => height(items, t.id)));
}
export function possibleParents(items: Item[], a: Item) {
  const block = new Set([a, ...descendants(items, a.id)].map((i) => i.id));
  const h = height(items, a.id);
  return items.filter(
    (t) => t.task && t.group === a.group && !block.has(t.id) && h + level(items, t.id) <= 3,
  );
}
const validDay = (date: string) => /^\d{4}-\d{2}-\d{2}$/.test(date) && ymd(local(date)) === date;
const validTime = (value: string) => /^(?:[01]\d|2[0-3]):[0-5]\d$/.test(value);
export function validation(a: Item, items: Item[]) {
  if (!a.title.trim()) return '请输入标题';
  if (a.parent && !possibleParents(items, a).some((t) => t.id === a.parent))
    return '主任务必须同组，不能形成循环或超过三级';
  if (!a.start) return !a.task || a.repeat.freq ? '请选择开始日期' : '';
  if (!validDay(a.start) || !validDay(a.end)) return '请选择有效的开始和结束日期';
  if (!a.all && (!validTime(a.from) || !validTime(a.to))) return '请选择有效的开始和结束时间';
  if (!a.all && !a.repeat.freq && !validLocalTime(a.start + 'T' + a.from)) return '该本地时间不存在';
  if (a.end < a.start || (!a.all && a.start === a.end && a.from >= a.to))
    return '结束时间必须晚于开始时间';
  return repeatError(a);
}
function repeatError(a: Item) {
  const r = a.repeat;
  if (!r.freq) return '';
  if (!['hour', 'day', 'work', 'week', 'month', 'year'].includes(r.freq)) return '请选择有效的重复频率';
  if (r.freq === 'hour' && a.all) return '按小时重复需要关闭全天并设置开始和结束时间';
  const day = r.day ?? Number(a.start.slice(-2));
  const m = r.month ?? Number(a.start.slice(5, 7));
  if (['month', 'year'].includes(r.freq) && (!Number.isInteger(day) || day < 1 || day > 31))
    return '日期应为 1 到 31 日';
  if (r.freq === 'year') {
    if (!Number.isInteger(m) || m < 1 || m > 12) return '月份应为 1 到 12 月';
    if (day > new Date(2000, m, 0).getDate()) return '该月份没有这一天';
  }
  if (!Number.isInteger(r.step) || r.step < 1 || r.step > 999) return '间隔必须为 1 到 999 的整数';
  if (r.freq === 'week' && (!r.days.length || r.days.some((d) => !Number.isInteger(d) || d < 0 || d > 6)))
    return '请至少选择一天';
  if (r.freq === 'week' && new Set(r.days).size !== r.days.length) return '重复日不能重复选择';
  if (!['never', 'count', 'date'].includes(r.end)) return '请选择有效的结束条件';
  if (r.end === 'date' && !validDay(r.until)) return '请选择有效的截止日';
  if (r.end === 'date' && r.until < a.start) return '截止日不能早于开始日';
  if (r.end === 'count' && (!Number.isInteger(r.count) || r.count < 1 || r.count > 9999))
    return '重复次数应为 1 到 9999 的整数';
  if (!upcoming(a, 1).length) return '该区间没有符合规则的日期';
  return '';
}
// Ignore inactive fields and object property order when deciding whether to reset per-occurrence data.
export function sameSeries(a: Item, b: Item) {
  const r = a.repeat;
  const other = b.repeat;
  if (r.freq !== other.freq || a.start !== b.start) return false;
  if (!r.freq) return true;
  if (r.step !== other.step || r.end !== other.end) return false;
  if (r.end === 'count' && r.count !== other.count) return false;
  if (r.end === 'date' && r.until !== other.until) return false;
  if (r.freq === 'hour') return a.from === b.from;
  if (r.freq === 'week') return r.days.length === other.days.length && r.days.every((d) => other.days.includes(d));
  if (r.freq === 'year') {
    const m = Number(a.start.slice(5, 7));
    if ((r.month ?? m) !== (other.month ?? m)) return false;
  }
  if (r.freq === 'month' || r.freq === 'year') {
    const day = Number(a.start.slice(-2));
    return (r.day ?? day) === (other.day ?? day);
  }
  return true;
}
export function write(items: Item[], a: Item, children: Item[]) {
  const remove = new Set([a, ...descendants(items, a.id)].map((t) => t.id));
  const tree = [
    { ...a, title: a.title.trim() },
    ...descendants(items, a.id).map((t) => ({ ...t, group: a.group })),
    ...children.map((t) => ({ ...t, parent: a.id, group: a.group })),
  ];
  return [...items.filter((t) => !remove.has(t.id)), ...tree];
}
export function copyTree(all: Item[], a: Item) {
  const tree = [a, ...descendants(all, a.id)];
  const ids = new Map(tree.map((t) => [t.id, uid()]));
  return tree.map((t) => ({
    ...t,
    id: ids.get(t.id)!,
    parent: ids.get(t.parent) || t.parent,
    title: t === a ? a.title + '（副本）' : t.title,
    pin: false,
    done: [],
    skip: [],
    doing: [],
    lanes: {},
  }));
}
export function trash(db: Data, a: Item): Data {
  const items = [a, ...descendants(db.items, a.id)],
    ids = new Set(items.map((t) => t.id));
  return {
    ...db,
    items: db.items.filter((t) => !ids.has(t.id)),
    trash: [{ id: uid(), items, at: new Date().toLocaleString('zh-CN', { hour12: false }) }, ...db.trash],
  };
}
export function restore(db: Data, b: Batch) {
  const [root, ...kids] = b.items;
  if (!root) return db;
  const parent = possibleParents([...db.items, ...b.items], root).some((t) => t.id === root.parent)
    ? root.parent
    : '';
  return {
    ...db,
    items: [...db.items, { ...root, parent }, ...kids],
    trash: db.trash.filter((x) => x.id !== b.id),
  };
}
const utc = (s: string) => new Date(s + 'T00:00:00Z');
const stamp = (d: Date) => d.toISOString().slice(0, 10);
function rule(a: Item) {
  const r = a.repeat;
  return new RRule({
    dtstart: utc(a.start),
    freq: (
      {
        day: RRule.DAILY,
        work: RRule.WEEKLY,
        week: RRule.WEEKLY,
        month: RRule.MONTHLY,
        year: RRule.YEARLY,
      } as Record<string, number>
    )[r.freq]!,
    interval: r.step,
    bymonthday: r.freq === 'month' || r.freq === 'year' ? r.day ?? Number(a.start.slice(-2)) : null,
    bymonth: r.freq === 'year' ? r.month ?? Number(a.start.slice(5, 7)) : null,
    byweekday: r.freq === 'week' ? r.days : r.freq === 'work' ? [0, 1, 2, 3, 4] : null,
    until: r.end === 'date' ? utc(r.until) : null,
    // Timed series count only local times that actually exist.
    count: a.all && r.end === 'count' ? r.count : null,
  });
}
// Use wall-clock hours, not elapsed UTC hours. Jump to the visible range for open-ended series.
// Nonexistent local times do not consume a count. A repeated local time has one occurrence key.
function* hourly(a: Item, first: string, last: string, reverse = false): Generator<string> {
  const r = a.repeat;
  const origin = Date.parse(a.start + 'T' + a.from + 'Z');
  const stride = r.step * 3600000;
  const min = Math.max(0, Math.ceil((Date.parse(first + 'T00:00Z') - origin) / stride));
  const end = r.end === 'date' && r.until < last ? r.until : last;
  const max = Math.floor((Date.parse(end + 'T23:59Z') - origin) / stride);
  if (max < min || stride <= 0) return;
  if (reverse && r.end === 'count') {
    yield* Array.from(hourly(a, first, last)).reverse();
    return;
  }
  let remaining = r.end === 'count' ? r.count : Infinity;
  let index = reverse ? max : r.end === 'count' ? 0 : min;
  for (; index >= 0 && index <= max && remaining > 0; index += reverse ? -1 : 1) {
    if (reverse && index < min) break;
    const key = new Date(origin + index * stride).toISOString().slice(0, 16);
    if (!validLocalTime(key)) continue;
    remaining--;
    if (index >= min) yield key;
  }
}
function validLocalTime(key: string) {
  const d = new Date(key);
  return ymd(d) === key.slice(0, 10) && d.getHours() === Number(key.slice(11, 13)) && d.getMinutes() === Number(key.slice(14));
}
function occursLocally(a: Item, key: string) {
  return a.all || validLocalTime(key + 'T' + a.from);
}
// Iterate from the origin only when a count depends on earlier DST gaps.
function visitDates(a: Item, last: string, visit: (day: string) => boolean) {
  let remaining = a.repeat.end === 'count' ? a.repeat.count : Infinity;
  rule(a).between(utc(a.start), utc(last), true, (date) => {
    const key = stamp(date);
    if (!occursLocally(a, key)) return true;
    return visit(key) && --remaining > 0;
  });
}
export function upcoming(a: Item, n = 3) {
  if (!a.repeat.freq) return a.start && n > 0 ? [a.start] : [];
  const keys: string[] = [];
  if (n <= 0) return keys;
  if (a.repeat.freq === 'hour') {
    for (const key of hourly(a, a.start, '9999-12-31')) {
      keys.push(key);
      if (keys.length >= n) break;
    }
  } else {
    visitDates(a, '9999-12-31', (key) => keys.push(key) < n);
  }
  return keys;
}
// Completion, skips and board state always use the original recurrence key.
export function instance(a: Item, date: string, now: number): Occ {
  const byHour = a.repeat.freq === 'hour';
  const key = !a.repeat.freq ? 'once' : byHour && date.length === 10 ? date + 'T' + a.from : date;
  const start = date.slice(0, 10);
  const from = byHour ? key.slice(11) : a.from;
  const finish = mins(a.to) + (byHour ? mins(from) - mins(a.from) : 0);
  const slot = a.overrides?.[key] ?? {
    start,
    end: start ? shift(start, diff(a.end, a.start) + Math.floor(finish / 1440)) : '',
    from,
    to: byHour ? time((finish + 1440) % 1440) : a.to,
    all: a.all,
    task: a.task,
    savedMinutes: a.savedMinutes,
    fromEvent: a.fromEvent,
  };
  const last = slot.end;
  const due = last ? Date.parse(slot.all ? shift(last, 1) + 'T00:00' : last + 'T' + slot.to) : Infinity;
  return {
    item: a,
    slot,
    date: slot.start,
    last,
    key,
    status: a.done.includes(key) ? 1 : due <= now ? 2 : 0,
    doing: a.doing.includes(key),
  };
}
export function between(a: Item, start: string, end: string, now: number) {
  if (!a.start) return [];
  if (!a.repeat.freq) return a.end >= start && a.start <= end ? [instance(a, a.start, now)] : [];
  const first = shift(start, -diff(a.end, a.start));
  let keys: string[];
  if (a.repeat.freq === 'hour') {
    keys = [...hourly(a, shift(first, -1), end)];
  } else if (!a.all && a.repeat.end === 'count') {
    keys = [];
    visitDates(a, end, (key) => {
      if (key >= first) keys.push(key);
      return true;
    });
  } else {
    keys = rule(a).between(utc(first), utc(end), true).map(stamp).filter((key) => occursLocally(a, key));
  }
  // An occurrence dragged into this range may have originated outside the window.
  return [...new Set([...keys, ...Object.keys(a.overrides ?? {})])]
    .filter((key) => !a.skip.includes(key))
    .map((key) => instance(a, key, now))
    .filter((o) => o.last >= start && o.date <= end);
}
export function listRows(a: Item, now: number, tasksOnly = false) {
  if (!a.repeat.freq) return tasksOnly && !a.task ? [] : [instance(a, a.start, now)];
  const rows = new Map<number, Occ>();
  const insert = (key: string) => {
    if (a.skip.includes(key)) return;
    const o = instance(a, key, now);
    if (tasksOnly && !o.slot.task) return;
    const curr = rows.get(o.status);
    const stamp = (entry: Occ) => entry.date + entry.slot.from;
    if (!curr || (o.status === 0 ? stamp(o) < stamp(curr) : stamp(o) > stamp(curr))) rows.set(o.status, o);
  };
  if (a.repeat.freq === 'hour' && (!tasksOnly || a.task)) {
    const first = shift(ymd(new Date(now)), -diff(a.end, a.start) - 1);
    for (const key of hourly(a, first, '9999-12-31')) {
      if (!a.overrides?.[key]) insert(key);
      if (rows.has(0)) break;
    }
    if (!rows.has(2)) {
      for (const key of hourly(a, a.start, shift(first, -1), true)) {
        if (!a.overrides?.[key]) insert(key);
        if (rows.has(2)) break;
      }
    }
  } else if (!a.all && a.repeat.end === 'count' && (!tasksOnly || a.task)) {
    visitDates(a, '9999-12-31', (key) => {
      if (!a.overrides?.[key]) insert(key);
      return !rows.has(0);
    });
  } else if (!tasksOnly || a.task) {
    const r = rule(a),
      threshold = utc(shift(ymd(new Date(now)), -diff(a.end, a.start)));
    for (let d = r.after(threshold, true); d && !rows.has(0); d = r.after(d)) {
      const key = stamp(d);
      if (!a.overrides?.[key] && occursLocally(a, key)) insert(key);
    }
    for (let d = r.before(threshold); d && !rows.has(2); d = r.before(d)) {
      const key = stamp(d);
      if (!a.overrides?.[key] && occursLocally(a, key)) insert(key);
    }
  }
  for (const key of [...a.done, ...Object.keys(a.overrides ?? {})]) insert(key);
  return [...rows.values()];
}
export function progress(o: Occ, state: number) {
  const { item: a, key } = o;
  const set = (s: string[], yes: boolean) => (yes ? [...new Set([...s, key])] : s.filter((v) => v !== key));
  const lanes = { ...a.lanes };
  delete lanes[key];
  return {
    ...a,
    ...(a.lanes ? { lanes } : {}),
    done: set(a.done, state === 2),
    doing: set(a.doing, state === 1),
  };
}
export function reschedule<T extends Slot>(a: T, day: string, t?: number): T {
  const days = diff(a.end, a.start) || 0;
  if (t === undefined) return { ...a, start: day, end: shift(day, days) };
  const duration = a.all ? (a.savedMinutes ?? 60) : days * 1440 + mins(a.to) - mins(a.from);
  const end = t + duration;
  return {
    ...a,
    all: false,
    start: day,
    end: shift(day, Math.floor(end / 1440)),
    from: time(t),
    to: time(end),
    savedMinutes: undefined,
  };
}
export function place(a: Item, key: string, slot: Slot): Item {
  if (!a.repeat.freq) return { ...a, ...slot };
  return { ...a, overrides: { ...a.overrides, [key]: slot } };
}
export function transfer(o: Occ, day: string, target: 'all' | 'date' | number, keepTask = false): Item {
  const { slot, item, key } = o;
  let next: Slot;
  if (target === 'all' && !slot.all) {
    const savedMinutes = diff(slot.end, slot.start) * 1440 + mins(slot.to) - mins(slot.from);
    next = { ...slot, start: day, end: day, all: true, task: true, fromEvent: !slot.task, savedMinutes };
  } else {
    next = reschedule(slot, day, typeof target === 'number' ? target : undefined);
    if (typeof target === 'number' && slot.fromEvent) {
      // Don't discard task-only changes made while the event was in the all-day row.
      next.task = !!(
        keepTask ||
        item.pin ||
        item.parent ||
        item.priority ||
        o.status === 1 ||
        o.doing ||
        item.lanes?.[key]
      );
      next.fromEvent = undefined;
    }
  }
  return place(item, key, next);
}

export function boardLane(o: Occ, board: BoardSettings) {
  if (board.mode === 'priority') return String(o.item.priority);
  if (o.status === 1) return 'done';
  const custom = o.item.lanes?.[o.key];
  return custom && board.columns.some((c) => c.id === custom) ? custom : o.doing ? 'doing' : 'todo';
}
export function moveCard(o: Occ, mode: BoardSettings['mode'], id: string): Item {
  if (mode === 'priority') return { ...o.item, priority: Number(id) };
  const a = progress(o, id === 'done' ? 2 : id === 'doing' ? 1 : 0);
  if (!['done', 'doing', 'todo'].includes(id)) a.lanes = { ...a.lanes, [o.key]: id };
  return a;
}
