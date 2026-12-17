import { RRule } from 'rrule';
export type Group = { id: string; name: string; color: string; pin: boolean };
export type Repeat = {
  freq: string;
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
export function validation(a: Item, items: Item[]) {
  if (!a.title.trim()) return '请输入标题';
  if (a.parent && !possibleParents(items, a).some((t) => t.id === a.parent))
    return '主任务必须同组，不能形成循环或超过三级';
  if (!a.start) return !a.task || a.repeat.freq ? '请选择开始日期' : '';
  if (!a.end || a.end < a.start || (!a.all && a.start === a.end && a.from >= a.to))
    return '结束时间必须晚于开始时间';
  const r = a.repeat;
  if (!r.freq) return '';
  if (!Number.isInteger(r.step) || r.step < 1 || r.step > 999) return '间隔必须为 1 到 999 的整数';
  if (r.freq === 'week' && !r.days.length) return '请至少选择一个星期';
  if (r.end === 'date' && (!r.until || r.until < a.start)) return '截止日不能早于开始日';
  if (r.end === 'count' && (!Number.isInteger(r.count) || r.count < 1 || r.count > 9999))
    return '重复次数应为 1 到 9999 的整数';
  if (!upcoming(a, 1).length) return '该区间没有符合规则的日期';
  return '';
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
    byweekday: r.freq === 'week' ? r.days : r.freq === 'work' ? [0, 1, 2, 3, 4] : null,
    until: r.end === 'date' ? utc(r.until) : null,
    count: r.end === 'count' ? r.count : null,
  });
}
export const upcoming = (a: Item, n = 3) =>
  rule(a)
    .all((_, i) => i < n)
    .map(stamp);
// Completion, skips and board state always use the original recurrence key.
export function instance(a: Item, date: string, now: number): Occ {
  const key = a.repeat.freq ? date : 'once';
  const slot = a.overrides?.[key] ?? {
    start: date,
    end: date ? shift(date, diff(a.end, a.start)) : '',
    from: a.from,
    to: a.to,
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
  const keys = rule(a)
    .between(utc(shift(start, -diff(a.end, a.start))), utc(end), true)
    .map(stamp);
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
    if (!curr || (o.status === 0 ? o.date < curr.date : o.date > curr.date)) rows.set(o.status, o);
  };
  if (!tasksOnly || a.task) {
    const r = rule(a),
      threshold = utc(shift(ymd(new Date(now)), -diff(a.end, a.start)));
    for (let d = r.after(threshold, true); d && !rows.has(0); d = r.after(d)) {
      const key = stamp(d);
      if (!a.overrides?.[key]) insert(key);
    }
    for (let d = r.before(threshold); d && !rows.has(2); d = r.before(d)) {
      const key = stamp(d);
      if (!a.overrides?.[key]) insert(key);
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
