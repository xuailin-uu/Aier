import { createSchedule, defaultBoard, make, monday, shift, today, type Data, type Item } from './model';

// Regenerate against the current week so every view, including today, has examples.
export function sampleSchedule(day = today()): Data {
  const db = createSchedule();
  db.board = {
    mode: 'status',
    columns: defaultBoard.columns.map((c, i) => (i ? c : { ...c, color: '#d13f5e' })),
  };
  db.groups[0]!.pin = true;
  const add = (title: string, group: number, date: string, options: Partial<Item> = {}) => {
    const entry = { ...make(db.groups[group]!.id, date), title, ...options };
    db.items.push(entry);
    return entry;
  };
  const meeting = (name: string, group: number, date: string, from: string, to: string) =>
    add(name, group, date, { task: false, all: false, from, to });
  const week = monday(day);
  const plan = [
    ['每周项目例会', 0, '09:00', '10:00'],
    ['竞品调研', 2, '14:00', '15:30'],
    ['交互原型走查', 0, '10:00', '11:30'],
    ['产品设计评审', 0, '14:00', '15:30'],
    ['本周复盘', 2, '09:30', '10:30'],
    ['新书分享会', 1, '14:00', '16:00'],
    ['公园骑行', 3, '09:00', '11:00'],
  ] as const;
  plan.forEach(([name, group, from, to], i) => meeting(name, group, shift(week, i), from, to));
  meeting('整理会议纪要', 2, day, '16:00', '17:00').body = '## 会议记录\n\n- 确认本周目标\n- 跟进下次评审';
  const daily = add('晨跑', 3, week, { color: '#ed852e', done: [day] });
  daily.repeat = { ...daily.repeat, freq: 'day', end: 'count', count: 14 };
  const parent = add('准备评审材料', 0, day, {
    priority: 3,
    pin: true,
    doing: ['once'],
    body: '## 评审清单\n\n- 核对原型和交互流程\n- 汇总本周反馈',
  });
  add('补充交互说明', 0, '', { parent: parent.id, priority: 2 });
  add('预约体检', 1, day, { priority: 1 });
  add('提交调研报告', 0, shift(day, -2), { priority: 3 });
  add('整理参考资料', 0, shift(day, -1), { done: ['once'] });
  add('采购露营用品', 1, shift(day, 1));
  add('更新项目周报', 0, shift(week, 4), { priority: 2 });
  add('阅读笔记', 2, shift(day, 2), { doing: ['once'] });
  add('游泳训练', 3, shift(day, 2), { all: false, from: '17:00', to: '18:00' });
  add('周末短途旅行', 1, shift(week, 5), { end: shift(week, 6), task: false, all: true });
  return db;
}
