import { ColorChoices } from './Blossom';
import { lazy, Suspense, useLayoutEffect, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Dialog } from 'radix-ui';
import { ConfirmDialog } from '../../components/ui/ConfirmDialog';
import { useScheduleHandoff, useWorkspaceTabLease } from '../../lib/workspace-resources';
import type { PlannerEditHandoff } from '../../lib/ipc/bindings';
import { plannerDraft, plannerVersion, recoverChildren } from './handoff';
import { useProtectWorkspace } from '../../components/shell/WorkspaceProtection';
import { Switch } from '../../components/ui';
import type { WangMarkdownEditorHandle } from '../quick-drafts/markdown';
import { ScheduleSelect, ScheduleDate, ScheduleTime, RepeatFields } from './Fields';
import {
  X,
  Flag,
  FileText,
  SquarePen,
  Palette,
  Pin,
  Trash2,
  Copy,
  Plus,
  CalendarDays,
  Check,
  ChevronRight,
  CornerDownRight,
  Folder,
  GitBranch,
} from 'lucide-react';
import {
  flags,
  reschedule,
  sameSeries,
  today,
  shift,
  month,
  initialRule,
  mins,
  time,
  make,
  upcoming,
  possibleParents,
  level,
  height,
  validation,
  weekday,
  write,
  copyTree,
  progress,
  type Item,
  type Data,
  type Occ,
} from './model';

export function Modal({
  title,
  close,
  children,
  small = false,
  dirty = false,
  draft = null,
  recovered = null,
  discard = close,
  notes = false,
}: {
  title: string;
  close: () => void;
  children: ReactNode;
  small?: boolean;
  notes?: boolean;
  dirty?: boolean;
  draft?: PlannerEditHandoff | null;
  recovered?: PlannerEditHandoff | null;
  discard?: () => void;
}) {
  useWorkspaceTabLease('/schedule', !draft || (dirty && !draft.unsaved));
  useProtectWorkspace('/schedule', () =>
    dirty ? { description: title + '中有未保存的修改', discard, preserveOnHibernate: draft, recovered } : null,
  );
  useScheduleHandoff(draft, recovered);
  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content
          aria-describedby={undefined}
          className={
            notes
              ? 'dialog-content workspace-dialog schedule-notes'
              : 'dialog-content workspace-dialog planner-scope planner-modal' + (small ? ' compact' : '')
          }
          onEscapeKeyDown={(event) => {
            if (
              document.querySelector(
                '.planner-modal .flowerPanel:popover-open, .planner-modal .ant-picker-dropdown:not(.ant-picker-dropdown-hidden)',
              )
            )
              event.preventDefault();
          }}
          onOpenAutoFocus={(event) => {
            const field = (event.target as HTMLElement).querySelector<HTMLInputElement>(
              '.titleInput, .groupForm input',
            );
            if (field) {
              event.preventDefault();
              field.focus();
            }
          }}
        >
          <header>
            <Dialog.Title asChild>
              <strong>{title}</strong>
            </Dialog.Title>
            <button type="button" aria-label="关闭" title="关闭" onClick={close}>
              <X />
            </button>
          </header>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
export function Priority({ value, marker = false }: { value: number; marker?: boolean }) {
  if (marker && !value) return null;
  return (
    <Flag
      className={marker ? 'priority-marker' : undefined}
      aria-label={marker ? ['', '低优先级', '中优先级', '高优先级'][value] : undefined}
      aria-hidden={!marker}
      size={marker ? 14 : 16}
      style={{ color: flags[value] }}
      fill={value ? 'currentColor' : 'none'}
    />
  );
}
const MarkdownEditor = lazy(() =>
  import('../quick-drafts/markdown').then(({ WangMarkdownEditor, MarkdownContextMenu }) => ({
    default: function ScheduleMarkdown({
      editorRef,
      ...props
    }: React.ComponentProps<typeof WangMarkdownEditor> & {
      editorRef: React.RefObject<WangMarkdownEditorHandle | null>;
    }) {
      return (
        <MarkdownContextMenu editorRef={editorRef}>
          <WangMarkdownEditor {...props} ref={editorRef} />
        </MarkdownContextMenu>
      );
    },
  })),
);
type EditorProps = {
  db: Data;
  occ: Occ;
  recovered: PlannerEditHandoff | null;
  checkpoint: (draft: PlannerEditHandoff | null) => void;
  close: () => void;
  save: (items: Item[], focus: Item, message: string) => void;
  remove: (o: Occ) => void;
  open: (a: Item) => void;
  skip: (o: Occ) => void;
};
export function Editor({ db, occ, close, save, remove, open, skip, recovered, checkpoint }: EditorProps) {
  const { item: orig } = occ,
    items = db.items,
    exists = items.some((t) => t.id === orig.id);
  const [a, set] = useState(() => recovered ? { ...orig, title: recovered.title, body: recovered.body } : orig),
    [notes, showNotes] = useState(false),
    [error, err] = useState(''),
    [child, name] = useState(recovered?.child ?? ''),
    [kids, children] = useState<Item[]>(() => recoverChildren(orig.group, recovered));
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    void plannerVersion(orig).then(
      value => { if (current) setVersion(value); },
      () => { if (current) setVersion(''); },
    );
    return () => { current = false; };
  }, [orig]);
  const checking = !!recovered && version === null;
  const conflict = !!recovered && !checking && (!exists || version !== recovered.baseVersion ||
    recovered.sourceId !== orig.id || recovered.occurrence !== occ.key);
  const patch = (p: Partial<Item>) => {
    set((old) => ({ ...old, ...p }));
    err('');
  };
  const r = a.repeat;
  const markdownRef = useRef<WangMarkdownEditorHandle>(null);
  const parents = possibleParents(items, a),
    depth = a.parent ? level(items, a.parent) + 1 : 1;
  const reset = !!(orig.repeat.freq || r.freq) && !sameSeries(a, orig);
  const moved = !reset && a.overrides?.[occ.key];
  const already = items.filter((t) => t.parent === a.id);
  const pending = kids.length > 0 || !!child.trim();
  const dirty = checking || conflict || JSON.stringify(a) !== JSON.stringify(orig) || pending || !!child;
  const [pendingAction, requestAction] = useState<() => void>();
  const draft = useMemo(() =>
    version && exists && !error && !notes && !pendingAction && !conflict
      ? plannerDraft(occ, a, child, kids, version) : null,
    [version, exists, error, notes, pendingAction, conflict, occ, a, child, kids],
  );
  useLayoutEffect(() => {
    checkpoint(draft);
    return () => checkpoint(null);
  }, [checkpoint, draft]);
  const jump = (fn: () => void) => {
    if (dirty) requestAction(() => fn);
    else fn();
  };
  const changeStart = (s: string) => {
    if (!s || s.length !== 10) return;
    const current = a.start || s;
    const delta = Math.max(0, Math.round((Date.parse(a.end || s) - Date.parse(current)) / 86400000));
    patch({
      start: s,
      end: shift(s, delta),
      repeat:
        r.freq === 'week' && r.days.length === 1 && r.days[0] === weekday(current)
          ? { ...r, days: [weekday(s)] }
          : r,
    });
  };
  const addChild = () => {
    if (child.trim()) {
      children([...kids, { ...make(a.group, ''), title: child.trim() }]);
      name('');
    }
  };
  const dateError = validation({ ...a, title: '日期' }, items);
  function submit(copy = false) {
    if (checking || (conflict && exists && !copy)) return;
    const msg = validation(a, items);
    if (msg) return err(msg);
    if (depth >= 3 && pending) return err('最多三级，请移除新增子任务或更换主任务');
    const extra = child.trim() ? [...kids, { ...make(a.group, ''), title: child.trim() }] : kids;
    const current = reset ? { ...a, done: [], skip: [], doing: [], lanes: {}, overrides: {} } : a;
    if (reset && !orig.repeat.freq && a.done.includes('once')) current.done = upcoming(a, 1);
    const result = write(items, current, extra);
    if (copy) {
      const copies = copyTree(result, result.find((i) => i.id === a.id)!);
      save([...items, ...copies], copies[0]!, '已创建副本，原件未修改');
    } else save(result, current, exists ? '已保存修改' : a.task ? '已创建待办' : '已创建日程');
  }
  const title = (exists ? '编辑' : '新建') + (a.task ? '待办' : '日程');
  const back = () => {
    const body = markdownRef.current?.flush();
    if (body !== undefined) patch({ body });
    showNotes(false);
  };
  return (
    <Modal
      notes={notes}
      title={notes ? (a.title.trim() || title) + ' · Markdown 说明' : title}
      dirty={dirty || notes}
      draft={draft}
      recovered={recovered}
      discard={close}
      close={notes ? back : () => jump(close)}
    >
      {notes ? (
        <>
          <div className="schedule-notes-body">
            <Suspense fallback={<p>正在加载 Markdown 编辑器…</p>}>
              <MarkdownEditor
                editorRef={markdownRef}
                value={a.body}
                ariaLabel="Markdown 说明"
                disabled={false}
                onChange={(body) => patch({ body })}
                onSave={back}
              />
            </Suspense>
          </div>
          <footer className="dialog-actions">
            <button type="button" className="button button--primary" onClick={back}>
              完成并返回
            </button>
          </footer>
        </>
      ) : (
        <>
          <ConfirmDialog
            open={!!pendingAction}
            title="放弃未保存的修改？"
            description="继续后将丢失当前编辑的内容。"
            confirmLabel="放弃修改"
            onOpenChange={(open) => {
              if (!open) requestAction(undefined);
            }}
            onConfirm={() => pendingAction?.()}
          />
          <form
            className="editing"
            onSubmit={(e) => {
              e.preventDefault();
              submit();
            }}
          >
            <div className="scroll">
              <div className="row titleRow">
                {(a.task || (moved && moved.task)) && (
                  <button
                    type="button"
                    className="check"
                    aria-label="标记完成"
                    aria-pressed={a.done.includes(occ.key)}
                    disabled={!!orig.repeat.freq && reset}
                    onClick={() => patch(progress({ ...occ, item: a }, a.done.includes(occ.key) ? 0 : 2))}
                  >
                    {a.done.includes(occ.key) && <Check />}
                  </button>
                )}
                <input
                  className="titleInput"
                  aria-label="标题"
                  placeholder={a.task ? '输入待办标题' : '输入日程标题'}
                  maxLength={140}
                  value={a.title}
                  onChange={(e) => patch({ title: e.target.value })}
                  ref={(el) => {
                    if (el && !exists) el.autofocus = true;
                  }}
                />
                {a.task && <Priority value={a.priority} marker />}
                {a.task && (
                  <button
                    type="button"
                    title={a.pin ? '取消置顶' : '置顶'}
                    aria-pressed={a.pin}
                    className={a.pin ? 'active' : ''}
                    onClick={() => patch({ pin: !a.pin })}
                  >
                    <Pin fill={a.pin ? 'currentColor' : 'none'} />
                  </button>
                )}
              </div>
              <div className="field">
                <span>
                  <FileText />
                  说明
                </span>
                <button type="button" className="schedule-write" onClick={() => showNotes(true)}>
                  <SquarePen size={15} />
                  {a.body ? '编辑 Markdown 说明' : '添加 Markdown 说明'}
                </button>
              </div>
              <div className="field">
                <span>
                  <Folder />
                  分组
                </span>
                <ScheduleSelect
                  label="移动到分组"
                  value={a.group}
                  options={db.groups.map((g) => [g.id, g.name])}
                  onChange={(group) => patch({ group, parent: '' })}
                />
              </div>
              <div className="field colorField">
                <span>
                  <Palette />
                  颜色
                </span>
                <button
                  type="button"
                  className="follow"
                  aria-pressed={!a.color}
                  onClick={() => patch({ color: '' })}
                >
                  <i style={{ background: db.groups.find((g) => g.id === a.group)?.color }} />
                  跟随分组
                </button>
                <ColorChoices
                  value={a.color}
                  inherited={db.groups.find((g) => g.id === a.group)?.color}
                  onPick={(color) => patch({ color })}
                />
              </div>
              {a.task && (
                <>
                  <div className="field">
                    <span>
                      <Flag />
                      优先级
                    </span>
                    <div className="choices">
                      {[3, 2, 1, 0].map((i) => (
                        <button
                          type="button"
                          key={i}
                          aria-pressed={a.priority === i}
                          onClick={() => patch({ priority: i })}
                        >
                          <Priority value={i} />
                          {['无', '低', '中', '高'][i]}
                        </button>
                      ))}
                    </div>
                  </div>
                  <div className="field">
                    <span>
                      <GitBranch />
                      主任务
                    </span>
                    <ScheduleSelect
                      label="关联主任务"
                      value={a.parent || 'none'}
                      onChange={(parent) => patch({ parent: parent === 'none' ? '' : parent })}
                      options={[
                        ['none', '无主任务'],
                        ...parents
                          .filter((p) => !pending || level(items, p.id) === 1)
                          .map((p) => [p.id, (level(items, p.id) === 2 ? '↳ ' : '') + p.title] as const),
                      ]}
                    />
                    <small>第 {depth} 级 / 共 3 级</small>
                  </div>
                  {orig.group !== a.group && (orig.parent || height(items, a.id) > 1) && (
                    <p className="hint">子任务随主任务移动，原跨组关联将解除。</p>
                  )}
                </>
              )}
              {moved && (
                <div className="occurrenceNote">
                  <div>
                    <strong>本次安排</strong>　{moved.start} {moved.all ? '全天' : moved.from}
                    {moved.end !== moved.start && ' 至 ' + moved.end}
                    {!moved.all && (moved.end === moved.start ? ' – ' : ' ') + moved.to}
                  </div>
                  <button
                    className="link"
                    type="button"
                    onClick={() => {
                      const overrides = { ...a.overrides };
                      delete overrides[occ.key];
                      patch({ overrides });
                    }}
                  >
                    恢复系列时间
                  </button>
                </div>
              )}
              <div className="dates">
                <div className="row">
                  <strong>
                    <CalendarDays />
                    {moved ? '系列日期与时间' : '日期与时间'}
                  </strong>
                  <div className="row">
                    {a.task && (
                      <button
                        type="button"
                        className="link"
                        onClick={() =>
                          a.start
                            ? patch({ start: '', end: '', repeat: initialRule() })
                            : changeStart(today())
                        }
                      >
                        {a.start ? '清除日期' : '添加日期'}
                      </button>
                    )}
                    {a.start && (
                      <label>
                        <Switch aria-label="全天" checked={a.all} onCheckedChange={(all) => patch({ all })} />
                        全天
                      </label>
                    )}
                  </div>
                </div>
                <div className="shortcuts">
                  {['今天', '明天', '下周', '下个月'].map((label, i) => (
                    <button
                      type="button"
                      key={label}
                      onClick={() =>
                        changeStart([today(), shift(today(), 1), shift(today(), 7), month(today(), 1)][i]!)
                      }
                    >
                      {label}
                    </button>
                  ))}
                </div>
                {a.start && (
                  <>
                    <div className="schedule-range">
                      {(['start', 'end'] as const).map((key, i) => (
                        <div key={key}>
                          <span>{i ? '结束' : '开始'}</span>
                          <ScheduleDate
                            label={i ? '结束日期' : '开始日期'}
                            min={i ? a.start : '1900-01-01'}
                            value={a[key]}
                            onChange={(value) => (i ? patch({ end: value }) : changeStart(value))}
                          />
                          {!a.all && (
                            <ScheduleTime
                              label={i ? '结束时间' : '开始时间'}
                              value={i ? a.to : a.from}
                              onChange={(value) => {
                                if (i) patch({ to: value });
                                else if (a.start === a.end && value >= a.to) {
                                  const end = mins(value) + 30;
                                  patch({
                                    from: value,
                                    to: time(end),
                                    end: end >= 1440 ? shift(a.start, 1) : a.end,
                                  });
                                } else patch({ from: value });
                              }}
                            />
                          )}
                        </div>
                      ))}
                    </div>
                    <RepeatFields
                      item={a}
                      error={dateError}
                      change={(repeat) => patch({ repeat })}
                      changeMinute={(minute) => patch(reschedule(a, a.start, Math.floor(mins(a.from) / 60) * 60 + minute))}
                    />
                  </>
                )}
              </div>
              {orig.repeat.freq && (
                <p className="hint">
                  当前日期 {occ.date}{orig.repeat.freq === 'hour' && ' ' + occ.slot.from}。完成仅作用于本次，编辑及删除作用于整个系列。
                  {reset && '修改规则或起点会重置单次改期、完成、跳过和看板记录。'}
                </p>
              )}
              {a.task && (
                <div className="subtasks">
                  <strong>
                    <GitBranch />
                    子任务 {already.length + kids.length || ''}
                  </strong>
                  {already.map((t) => (
                    <button type="button" className="child" key={t.id} onClick={() => jump(() => open(t))}>
                      <CornerDownRight />
                      <span className="grow">{t.title}</span>
                      <Priority value={t.priority} marker />
                      <ChevronRight />
                    </button>
                  ))}
                  {kids.map((t) => (
                    <button
                      type="button"
                      className="child"
                      key={t.id}
                      onClick={() => children(kids.filter((k) => k.id !== t.id))}
                    >
                      <CornerDownRight />
                      <span className="grow">{t.title}</span>
                      <X />
                    </button>
                  ))}
                  {depth < 3 ? (
                    <div className="row addChild">
                      <input
                        aria-label="子任务标题"
                        value={child}
                        placeholder="添加子任务，回车确认"
                        maxLength={140}
                        onChange={(e) => name(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                            e.preventDefault();
                            addChild();
                          }
                        }}
                      />
                      <button type="button" title="添加子任务" disabled={!child.trim()} onClick={addChild}>
                        <Plus />
                      </button>
                    </div>
                  ) : (
                    <small>已到第三级，不能继续添加子任务</small>
                  )}
                </div>
              )}
            </div>
            {conflict && <div role="alert">{exists
              ? '原日程已更改。编辑缓冲已保留，请创建副本以保留两份内容。'
              : '原日程已移除。编辑缓冲已保留，保存会新建独立待办。'}</div>}
            {error && (!r.freq || error !== dateError) && <div role="alert">{error}</div>}
            <footer className="dialog-actions">
              {exists && (
                <>
                  <button type="button" title="删除" className="red" disabled={checking || conflict} onClick={() => jump(() => remove(occ))}>
                    <Trash2 />
                  </button>
                  <button
                    className="button button--secondary"
                    type="button"
                    title="创建副本"
                    aria-label="创建副本"
                    disabled={checking}
                    onClick={() => submit(true)}
                  >
                    <Copy />
                    创建副本
                  </button>
                  {orig.repeat.freq && (
                    <button
                      className="button button--secondary"
                      type="button"
                      disabled={checking || conflict}
                      onClick={() => jump(() => skip(occ))}
                    >
                      跳过本次
                    </button>
                  )}
                </>
              )}
              <div className="spacer" />
              <button className="button button--secondary" type="button" onClick={close}>
                取消
              </button>
              <button type="submit" className="button button--primary" disabled={checking || (conflict && exists)}>
                保存
              </button>
            </footer>
          </form>
        </>
      )}
    </Modal>
  );
}
