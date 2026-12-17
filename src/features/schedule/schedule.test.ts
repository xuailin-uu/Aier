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
  it('首次展示本周模拟数据，个人日程在另一个快照中', () => {
    memoryStorage();
    expect(currentSource()).toBe('examples');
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
