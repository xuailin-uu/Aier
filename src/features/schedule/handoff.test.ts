import { describe, expect, it, vi } from 'vitest';
import { plannerDraft, plannerVersion, recoverChildren, restorePlannerEditor } from './handoff';
import { createSchedule, instance, make, write } from './model';
import type { PlannerHandoff } from '../../lib/ipc/bindings';

function existing() {
  const db = createSchedule();
  const event = { ...make(db.groups[0]!.id, '2026-12-26'), title: '原文' };
  event.repeat.freq = 'day';
  db.items = [event];
  return { event, db, occurrence: instance(event, '2026-12-27', Date.now()) };
}

describe('日程视图和编辑交接', () => {
  it('重复事项按原实例恢复，保留正文、子项和最后输入，不自动提交', async () => {
    const { db, event, occurrence } = existing();
    const input = JSON.stringify(db);
    const child = { ...make(event.group, ''), title: '待确认子项' };
    const version = await plannerVersion(event);
    const draft = plannerDraft(occurrence, { ...event, title: '新标题', body: '未保存正文' }, '正在输入', [child], version);
    expect(draft).toMatchObject({ occurrence: '2026-12-27', unsaved: true });
    const page: PlannerHandoff = {
      source: 'personal', view: '看板', anchor: '2026-12-28', filter: '', fold: {}, status: 0,
      sidebar: true, sidebarWidth: null, rail: true, query: '', edit: draft,
    };
    expect(restorePlannerEditor(page, 'examples', db, Date.now())).toBeNull();
    const store = vi.fn();
    vi.stubGlobal('localStorage', { setItem: store });
    try {
      const result = restorePlannerEditor(page, 'personal', db, Date.now())!;
      expect(result.o.key).toBe('2026-12-27');
      expect(result.draft).toMatchObject({ title: '新标题', body: '未保存正文', child: '正在输入' });
      expect(await plannerVersion(result.o.item)).toBe(version);
      const kids = recoverChildren(event.group, result.draft);
      expect(kids).toEqual([child]);
      expect(write(db.items, result.o.item, kids).map(item => item.id)).toEqual([event.id, child.id]);
      expect(JSON.stringify(db)).toBe(input);
      expect(store).not.toHaveBeenCalled();
      const missing = restorePlannerEditor(page, 'personal', { ...db, items: [] }, Date.now())!;
      expect(missing.o.item.id).not.toBe(event.id);
      expect(missing.draft.body).toBe('未保存正文');
    } finally { vi.unstubAllGlobals(); }
  });

  it('字段顺序不影响版本，真实变更产生冲突，未支持表单不交付部分草稿', async () => {
    const { event, occurrence } = existing();
    const version = await plannerVersion(event);
    expect(version).toMatch(/^[0-9a-f]{64}$/);
    expect(await plannerVersion({ title: event.title, ...Object.fromEntries(Object.entries(event).reverse()) } as typeof event)).toBe(version);
    expect(await plannerVersion({ ...event, body: '其他修改' })).not.toBe(version);
    expect(plannerDraft(occurrence, event, '', [], version)).toMatchObject({ unsaved: false });
    expect(plannerDraft(occurrence, event, ' ', [], version)).toMatchObject({ unsaved: true });
    expect(plannerDraft(occurrence, { ...event, end: '2026-12-27' }, '', [], version)).toBeNull();
    expect(plannerDraft(occurrence, { ...event, repeat: { ...event.repeat, step: 2 } }, '', [], version)).toBeNull();
  });
});
