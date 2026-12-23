import { afterEach, describe, expect, it, vi } from 'vitest';
import { navigationGroups, workspaceNavigationItem, routeLabels } from '../../lib/workspace-navigation';
import { performanceRoute } from '../../lib/ui-performance';
import {
  allDayTask,
  between,
  boardLane,
  copyTree,
  createSchedule,
  defaultBoard,
  instance,
  listRows,
  make,
  month,
  moveCard,
  possibleParents,
  progress,
  restore,
  sameSeries,
  transfer,
  trash,
  upcoming,
  validation,
  write,
  type Item,
} from './model';
import { sampleSchedule } from './examples';
import { currentSource, selectSource, parseSchedule, readSchedule, storeSchedule } from './storage';

const start = '2026-12-16';
const now = Date.parse(start + 'T08:30');
const db = createSchedule();
const task = { ...make(db.groups[0]!.id, start), title: '周报' };
const weekly: Item = {
  ...task,
  repeat: { ...task.repeat, freq: 'week', days: [2, 4], step: 2, end: 'count', count: 3 },
};
const snapshot = (items: Item[]) => JSON.stringify({ version: 1, data: { ...db, items } });

afterEach(() => vi.unstubAllGlobals());

describe('日程工作区', () => {
  it('功能区只有一个直达入口，标签和路由白名单一致', () => {
    expect(navigationGroups.filter((g) => g.id === 'schedule')).toMatchObject([
      { path: '/schedule', children: [] },
    ]);
    expect(workspaceNavigationItem('/schedule')?.label).toBe('日程');
    expect(routeLabels.get('/schedule')).toBe('日程');
    expect(performanceRoute('/schedule')).toBe('/schedule');
    expect(performanceRoute('/schedule/private')).toBeNull();
  });
  it('个人数据初始没有演示事项，默认分组标识在重新打开后稳定', () => {
    expect(db.groups).toHaveLength(4);
    expect(db).toEqual(createSchedule());
    expect(db.items).toEqual([]);
    expect(db.trash).toEqual([]);
  });
  it('仅有日期的全天待办使用斑马纹，完成后保留', () => {
    expect(allDayTask(instance(task, start, now))).toBe(true);
    expect(allDayTask(instance({ ...task, done: ['once'] }, start, now))).toBe(true);
    expect(allDayTask(instance({ ...task, task: false }, start, now))).toBe(false);
    expect(allDayTask(instance({ ...task, all: false }, start, now))).toBe(false);
    expect(allDayTask(instance(make(task.group, ''), '', now))).toBe(false);
  });
  it('跨日安排拖入全天区再移回时恢复时长和类型', () => {
    const meeting = { ...task, task: false, all: false, from: '23:30', to: '01:30', end: '2026-12-17' };
    const parked = transfer(instance(meeting, start, now), start, 'all');
    expect(parked).toMatchObject({ all: true, task: true, savedMinutes: 120 });
    expect(transfer(instance(parked, start, now), start, 600)).toMatchObject({
      task: false,
      from: '10:00',
      to: '12:00',
    });
  });
  it('重复项只移动选中日期，跨周后仍能完成和跳过', () => {
    expect(upcoming(weekly, 5)).toEqual([start, '2026-12-18', '2026-12-30']);
    const moved = transfer(instance(weekly, start, now), '2026-12-24', 600);
    const changed = progress(instance(moved, start, now), 2);
    const saved = parseSchedule(snapshot([{ ...changed, skip: ['2026-12-18'] }])).items[0]!;
    expect(between(saved, start, '2026-12-20', now)).toEqual([]);
    expect(between(saved, '2026-12-24', '2026-12-24', now)).toMatchObject([
      { key: start, status: 1, slot: { all: false, from: '10:00' } },
    ]);
    expect(between(saved, '2026-12-30', '2026-12-30', now)).toMatchObject([
      { status: 0, slot: { all: true } },
    ]);
  });
  it('间隔、闰日及重复日期校验', () => {
    expect(month('2028-01-31', 1)).toBe('2028-02-29');
    expect(validation({ ...weekly, repeat: { ...weekly.repeat, days: [] } }, [])).toBeTruthy();
    expect(validation({ ...weekly, repeat: { ...weekly.repeat, step: 0 } }, [])).toBeTruthy();
    expect(validation({ ...weekly, repeat: { ...weekly.repeat, step: 1 } }, [])).toBe('');
    expect(validation({ ...weekly, repeat: { ...weekly.repeat, step: 1000 } }, [])).toBeTruthy();
  });
  it('复制、换组、回收和恢复保留子任务结构', () => {
    const child = { ...make(task.group, ''), title: '检查图表', parent: task.id };
    const items = [task, child];
    expect(possibleParents(items, task)).toEqual([]);
    const copy = copyTree(items, task);
    expect(copy[1]!.parent).toBe(copy[0]!.id);
    expect(copy[0]!.id).not.toEqual(task.id);
    const group = db.groups[1]!.id;
    expect(write(items, { ...task, group }, []).every((i) => i.group === group)).toBe(true);
    const removed = trash({ ...db, items }, task);
    expect(removed.items).toEqual([]);
    expect(restore(removed, removed.trash[0]!).items).toEqual(items);
  });
  it('看板状态、优先级与单次完成状态联动', () => {
    const doing = moveCard(instance(task, start, now), 'status', 'doing');
    expect(boardLane(instance(doing, start, now), defaultBoard)).toBe('doing');
    const done = moveCard(instance(doing, start, now), 'status', 'done');
    expect(done.done).toEqual(['once']);
    expect(moveCard(instance(done, start, now), 'priority', '3').priority).toBe(3);
  });
  it('颜色、分组和回收站按版本持久化', () => {
    let raw = '';
    vi.stubGlobal('localStorage', {
      setItem: (_key: string, value: string) => {
        raw = value;
      },
      getItem: () => raw,
    });
    const data = trash({ ...db, items: [task] }, { ...task, color: '#fda345' });
    storeSchedule(data);
    expect(readSchedule()).toEqual({ writable: true, data });
  });
  it('拒绝损坏的本地内容、循环引用及未知版本，读取失败不回写', () => {
    const setItem = vi.fn();
    vi.stubGlobal('localStorage', { setItem, getItem: () => '{bad' });
    expect(readSchedule().writable).toBe(false);
    expect(setItem).not.toHaveBeenCalled();
    expect(() => parseSchedule(snapshot([{ ...task, parent: task.id }]))).toThrow();
    expect(() => parseSchedule(snapshot([{ ...task, group: 'missing' }]))).toThrow();
    expect(() => parseSchedule(snapshot([{ ...task, color: 'url(file)' }]))).toThrow();
    expect(() => parseSchedule(JSON.stringify({ version: 2, data: db }))).toThrow();
  });
});

describe('模拟日程隔离', () => {
  const memoryStorage = () => {
    const data = new Map<string, string>();
    vi.stubGlobal('localStorage', {
      getItem: (k: string) => data.get(k) ?? null,
      setItem: (k: string, v: string) => data.set(k, v),
    });
  };
  it('首次使用个人日程，启用模拟数据后展示本周示例', () => {
    memoryStorage();
    expect(currentSource()).toBe('personal');
    selectSource('examples');
    const sample = readSchedule(currentSource());
    expect(sample.data.items.some((a) => a.task && a.pin)).toBe(true);
    expect(sample.data.items.some((a) => !a.task && a.body)).toBe(true);
    storeSchedule(sample.data, 'examples');
    selectSource('personal');
    expect(readSchedule(currentSource()).data).toEqual(createSchedule());
  });
  it('已有个人记录时默认保留，切换和更新示例不覆盖原记录', () => {
    memoryStorage();
    const personal = { ...db, items: [task] };
    storeSchedule(personal);
    expect(currentSource()).toBe('personal');
    selectSource('examples');
    const first = sampleSchedule(start);
    storeSchedule(first, 'examples');
    expect(readSchedule(currentSource()).data).toEqual(first);
    storeSchedule(sampleSchedule('2027-01-01'), 'examples');
    selectSource('personal');
    expect(readSchedule(currentSource()).data).toEqual(personal);
  });
  it.each(['2026-12-28', '2027-01-01', '2027-01-03', '2028-02-29'])(
    '跨月、跨年与闰日 %s 仍可查看当日和三种状态',
    (day) => {
      const sample = sampleSchedule(day);
      const timestamp = Date.parse(day + 'T12:00');
      const all = sample.items.flatMap((a) => between(a, day, day, timestamp));
      expect(all.some((o) => !o.slot.task)).toBe(true);
      expect(all.some((o) => allDayTask(o) && o.status === 1)).toBe(true);
      expect(new Set(sample.items.flatMap((a) => listRows(a, timestamp, true)).map((o) => o.status))).toEqual(
        new Set([0, 1, 2]),
      );
      expect(() => parseSchedule(JSON.stringify({ version: 1, data: sample }))).not.toThrow();
    },
  );
});

describe('重复规则边界', () => {
  const series = (freq: string, patch: Partial<Item['repeat']> = {}, changes: Partial<Item> = {}): Item =>
    ({ ...task, ...changes, repeat: { ...task.repeat, freq, ...patch } });
  const hours = series('hour', { end: 'count', count: 3 }, { all: false, from: '22:59', to: '23:29' });
  it.each([true, false])('同日小时实例分别完成、跳过、改期，保存后不串联 task=%s', (isTask) => {
    const a = { ...hours, task: isTask };
    const keys = [start + 'T22:59', start + 'T23:59', '2026-12-17T00:59'];
    expect(upcoming(a, 4)).toEqual(keys);
    const [first, second, third] = between(a, start, '2026-12-17', now);
    expect(second?.slot).toMatchObject({ start, from: '23:59', end: '2026-12-17', to: '00:29' });
    expect(third?.slot).toMatchObject({ start: '2026-12-17', end: '2026-12-17', to: '01:29' });
    const moved = transfer(second!, '2027-01-01', 600);
    const changed = progress({ ...first!, item: moved }, 2);
    const saved = parseSchedule(snapshot([{ ...changed, skip: [third!.key] }])).items[0]!;
    expect(between(saved, start, '2026-12-17', now).map((o) => [o.key, o.status])).toEqual([[keys[0], 1]]);
    expect(between(saved, '2027-01-01', '2027-01-01', now)[0]).toMatchObject({ key: keys[1], status: 0 });
    expect(listRows(a, Date.parse(start + 'T23:40')).map((o) => o.key)).toEqual(keys.slice(0, 2));
  });
  it('每小时 00 分可用，截止日包含当天，跨天仍保留时长', () => {
    const a = series('hour', { end: 'date', until: start }, { all: false, from: '00:00', to: '01:30' });
    expect(upcoming(a, 30)).toHaveLength(24);
    expect(between(a, '2026-12-17', '2026-12-17', now)[0]?.slot).toMatchObject({ from: '23:00', to: '00:30' });
    expect(validation({ ...a, all: true }, [])).toContain('全天');
    expect(upcoming({ ...a, repeat: { ...a.repeat, step: 7 } }, 5).map((k) => k.slice(11)))
      .toEqual(['00:00', '07:00', '14:00', '21:00']);
  });
  it('按月指定日期，短月跳过，不提前消耗次数，旧快照沿用起点', () => {
    const a = series('month', { day: 31, end: 'count', count: 3 });
    const saved = parseSchedule(snapshot([a])).items[0]!;
    expect(upcoming(saved, 4)).toEqual(['2026-12-31', '2027-01-31', '2027-03-31']);
    expect(upcoming(series('month', { day: 1 }), 1)).toEqual(['2027-01-01']);
    expect(upcoming(series('month'), 2)).toEqual([start, '2027-01-16']);
  });
  it('指定月日与闰年，2100 年不闰', () => {
    const a = series('year', { month: 2, day: 29 }, { start: '2096-02-29', end: '2096-02-29' });
    expect(upcoming(a, 2)).toEqual(['2096-02-29', '2104-02-29']);
    expect(upcoming(series('year', { month: 12, day: 31 }), 1)).toEqual(['2026-12-31']);
    expect(validation(series('year', { month: 2, day: 29, end: 'date', until: '2028-02-28' }), []))
      .toContain('没有符合');
  });
  it.each([[0, 1], [13, 1], [1, 0], [1, 32], [2, 30], [4, 31]])('拒绝非法月日 %i/%i', (m, d) => {
    const a = series('year', { month: m, day: d });
    expect(validation(a, [])).toBeTruthy();
    expect(() => parseSchedule(snapshot([a]))).toThrow();
  });
  it('工作日跳过周末，每周多选按周一开始，截止日包含当天', () => {
    expect(upcoming(series('work'), 4)).toEqual([start, '2026-12-17', '2026-12-18', '2026-12-21']);
    expect(upcoming(series('week', { days: [6, 0], end: 'date', until: '2026-12-21' })))
      .toEqual(['2026-12-20', '2026-12-21']);
    expect(validation(series('week', { days: [7] }), [])).toBeTruthy();
    expect(validation(series('day', { end: 'date', until: '2026-12-15' }), [])).toBeTruthy();
    expect(upcoming(series('day', { end: 'date', until: start }))).toEqual([start]);
  });
  it('次数与间隔上下界、空值与小数', () => {
    for (const count of [1, 9999]) expect(validation(series('day', { end: 'count', count }), [])).toBe('');
    for (const count of [0, -1, 1.5, 10000]) expect(validation(series('day', { end: 'count', count }), [])).toBeTruthy();
    for (const step of [1, 999]) expect(validation(series('day', { step }), [])).toBe('');
    for (const step of [0, -1, 1.5, 1000]) expect(validation(series('day', { step }), [])).toBeTruthy();
    expect(validation(series('day', { end: 'date', until: '' }), [])).toBeTruthy();
  });
  it('拒绝无分钟的小时实例、越界时间与错误的日期', () => {
    for (const key of [start, start + 'T24:00', start + 'T00:60', '2027-02-29T09:00']) {
      expect(() => parseSchedule(snapshot([{ ...hours, done: [key] }]))).toThrow();
    }
  });
  it('清空、重复星期、错误日期及时间边界不能被自动纠正后保存', () => {
    expect(validation(series('week', { days: [1, 1] }), [])).toBeTruthy();
    expect(validation(series('day', { end: 'date', until: '2027-02-29' }), [])).toBeTruthy();
    expect(validation({ ...hours, from: '10:60' }, [])).toBeTruthy();
    expect(validation({ ...hours, to: '24:00' }, [])).toBeTruthy();
    expect(validation({ ...hours, start: '' }, [])).toBeTruthy();
    expect(validation(series('day', { end: 'count', count: 1 }), [])).toBe('');
    expect(upcoming(series('week', { days: [0, 1, 2, 3, 4, 5, 6] }), 2)).toEqual([start, '2026-12-17']);
  });
  it('按月和每年间隔不可能命中时拒绝保存', () => {
    const date = { start: '2027-02-01', end: '2027-02-01' };
    expect(validation(series('month', { day: 31, step: 12 }, date), [])).toContain('没有符合');
    expect(validation(series('year', { month: 2, day: 29, step: 4 }, date), [])).toContain('没有符合');
  });
  it('本地时间按实际存在的时刻计数，回拨的时刻仅一次', () => {
    const spring = '2026-03-08';
    const gap = new Date(spring + 'T02:30').getHours() !== 2;
    const a = { ...hours, start: spring, end: spring, from: '01:30', to: '01:50' };
    const keys = upcoming(a);
    expect(keys.map((k) => k.slice(11))).toEqual(gap ? ['01:30', '03:30', '04:30'] : ['01:30', '02:30', '03:30']);
    expect(between(a, spring, spring, now).map((o) => o.key)).toEqual(keys);
    const daily = series('day', { end: 'count', count: 2 }, {
      start: '2026-03-07', end: '2026-03-07', all: false, from: '02:30', to: '03:30',
    });
    const dates = ['2026-03-07', gap ? '2026-03-09' : spring];
    expect(upcoming(daily)).toEqual(dates);
    expect(between(daily, '2026-03-07', '2026-03-10', now).map((o) => o.key)).toEqual(dates);
    expect(listRows(daily, Date.parse(spring + 'T01:00')).find((o) => o.status === 0)?.date).toBe(dates[1]);
    const fall = '2026-11-01';
    expect(upcoming({ ...a, start: fall, end: fall, from: '00:30' }).map((k) => k.slice(11)))
      .toEqual(['00:30', '01:30', '02:30']);
  });
  it('回显或切换非生效字段不重置单次记录，改变小时起点或有效规则才重置', () => {
    expect(sameSeries(weekly, { ...weekly, repeat: { ...weekly.repeat, days: [4, 2], until: start } })).toBe(true);
    expect(sameSeries(hours, { ...hours, from: '22:00' })).toBe(false);
    expect(sameSeries(hours, { ...hours, to: '23:59' })).toBe(true);
    expect(sameSeries(series('month'), series('month', { day: 16 }))).toBe(true);
    expect(sameSeries(series('month'), series('month', { day: 31 }))).toBe(false);
    expect(sameSeries(series('year'), series('year', { month: 1 }))).toBe(false);
  });
});
