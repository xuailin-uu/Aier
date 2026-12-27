import { Tabs } from 'radix-ui';
import {
  useMemo,
  useState,
  useRef,
  useEffect,
  useLayoutEffect,
  type MouseEvent,
  type ReactNode,
} from 'react';
import {
  PanelLeftOpen,
  PanelLeftClose,
  Palette,
  Copy,
  ListFilter,
  TestTubeDiagonal,
  CalendarRange,
  ListChecks,
  CalendarCheck,
  ChevronRight,
  ChevronLeft,
  ChevronDown,
  Search,
  Pin,
  PinOff,
  Trash2,
  Plus,
  X,
  Ellipsis,
  Check,
  Folder,
  FolderPlus,
  RotateCcw,
  Repeat2,
  CalendarDays,
  CornerDownRight,
  SquarePen,
} from 'lucide-react';
import { usePanelRef } from 'react-resizable-panels';
import { Blossom, ColorChoices } from './Blossom';
import { Editor, Modal, Priority } from './Editor';
import { ConfirmDialog } from '../../components/ui/ConfirmDialog';
import { createPortal } from 'react-dom';
import { toast } from 'sonner';
import { showSaveSuccessToast as say, severeToastClassName } from '../../components/ui/Sonner';
import { useStatusBarTargets } from '../../components/shell/use-status-bar-targets';
import { readPageMetadata, usePageMetadata, usePageValue, useWorkspaceActivity, useWorkspaceTabLease } from '../../lib/workspace-resources';
import type { PlannerEditHandoff, PlannerHandoff } from '../../lib/ipc/bindings';
import { restorePlannerEditor } from './handoff';
import {
  ResizablePanel,
  ResizablePanelGroup,
  ResizableHandle,
  Switch,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
  DropdownMenuSeparator,
  DropdownMenuItem,
} from '../../components/ui';
import { RowActions, RowMenu, ScheduleActions, type Action } from './Actions';
import { ScheduleDate } from './Fields';
import { sampleSchedule } from './examples';
import { readSchedule, storeSchedule, useScheduleSource, type Source } from './storage';
import { Calendar, Dot, tint, occKey } from './Calendar';
import {
  make,
  progress,
  copyTree,
  defaultBoard,
  moveCard,
  level,
  descendants,
  restore,
  trash,
  views,
  colors,
  itemColor,
  allDayTask,
  between,
  uid,
  today,
  tabs,
  shift,
  month,
  local,
  reschedule,
  sameSeries,
  instance,
  listRows,
  type Data,
  type Group,
  type Item,
  type Occ,
  type Batch,
} from './model';
import './Planner.css';

type Layer =
  | { kind: 'skipped' }
  | { kind: 'resetExamples' }
  | { kind: 'date' }
  | { kind: 'group'; group: Group }
  | { kind: 'edit'; o: Occ; draft?: PlannerEditHandoff }
  | { kind: 'trash' }
  | { kind: 'remove'; o: Occ }
  | { kind: 'purge'; b?: Batch }
  | { kind: 'groupRemove'; group: Group };
const short = (s: string) => (s ? s.slice(5).replace('-', '/') : '');
export default function Planner() {
  const selected = useScheduleSource();
  const previous = readPageMetadata<PlannerHandoff | null>('/schedule', 'position', null);
  const source = previous?.edit && (previous.source === 'personal' || previous.source === 'examples')
    ? previous.source : selected;
  return <PlannerSource key={source} source={source} />;
}

function PlannerSource({ source }: { source: Source }) {
  const examples = source === 'examples';
  const active = useWorkspaceActivity();
  const [restored] = useState(() => {
    const previous = readPageMetadata<PlannerHandoff | null>('/schedule', 'position', null);
    return previous?.source === source ? previous : null;
  });
  const [{ data: db, writable }, commit] = useState(() => readSchedule(source));
  const [draft, setDraft] = useState<PlannerEditHandoff | null>(null);
  const [saveFailed, setSaveFailed] = useState(false);
  const [now, clock] = useState(Date.now),
    [view, switchView] = usePageValue('/schedule', 'view', restored?.view ?? '周'),
    [anchor, date] = usePageValue('/schedule', 'anchor', restored?.anchor ?? today());
  const [quick, chooseColor] = useState<{ x: number; y: number; id: string; kind: 'item' | 'group' }>();
  const quickItem = quick?.kind === 'item' ? db.items.find((i) => i.id === quick.id) : undefined;
  const quickGroup = quick?.kind === 'group' ? db.groups.find((g) => g.id === quick.id) : undefined;
  const [layer, dialog] = useState<Layer | null>(() => restorePlannerEditor(restored, source, db, now)),
    [query, search] = useState(restored?.query ?? ''),
    [selected, select] = usePageValue('/schedule', 'filter', restored?.filter ?? '');
  const filter = db.groups.some((g) => g.id === selected) ? selected : '';
  const [fold, hide] = usePageValue<Record<string, boolean>>(
      '/schedule',
      'fold',
      restored?.fold ?? Object.fromEntries(db.groups.map((g, i) => [g.id, i !== 0])),
    ),
    [current, choose] = usePageValue('/schedule', 'status', restored?.status ?? 0),
    [wideSidebar, setWideSidebar] = usePageValue('/schedule', 'sidebar', restored?.sidebar ?? true);
  const [compact, resize] = useState(false);
  const [drawer, setDrawer] = useState(false);
  const sidebar = compact ? drawer : wideSidebar;
  const panel = usePanelRef();
  const [sidebarWidth, setSidebarWidth] = usePageValue<string | number>(
    '/schedule',
    'sidebar-width',
    restored?.sidebarWidth ?? '18rem',
  );
  const toggleSide = compact ? setDrawer : setWideSidebar;
  // The drawer overlays the calendar. Keep the desktop panel mounted so resizing never resets its layout.
  useLayoutEffect(() => {
    const side = panel.current;
    if (!side) return;
    if (compact || !wideSidebar) side.collapse();
    else if (side.isCollapsed()) side.resize(sidebarWidth);
  }, [compact, panel, wideSidebar, sidebarWidth]);
  const [shortcut, setShortcut] = useState<'search' | 'groups' | 'pinned' | 'tasks'>();
  const [revealGroup, setRevealGroup] = useState<string>();
  const groupClick = useRef<number | undefined>(undefined);
  useEffect(() => () => clearTimeout(groupClick.current), [sidebar, query]);

  const root = useRef<HTMLElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const status = useStatusBarTargets('/schedule');
  const reveal = (target: NonNullable<typeof shortcut>) => {
    if (target !== 'search') {
      search('');
      hide((prev) => ({ ...prev, [target]: false }));
    }
    setShortcut(target);
    toggleSide(true);
  };
  useLayoutEffect(() => {
    if (!sidebar || !shortcut) return;
    const button =
      shortcut === 'search'
        ? input.current
        : root.current?.querySelector<HTMLButtonElement>(`[data-section="${shortcut}"]`);
    button?.focus({ preventScroll: true });
    if (shortcut === 'groups') root.current?.querySelector('.sideScroll')?.scrollTo(0, 0);
    if (shortcut === 'tasks') button?.closest('.tasksHead')?.scrollIntoView({ block: 'start' });
    setShortcut(undefined);
  }, [sidebar, shortcut]);

  function set(next: Data) {
    try {
      if (!writable) throw Error();
      storeSchedule(next, source);
      commit({ data: next, writable });
      setSaveFailed(false);
      return true;
    } catch {
      setSaveFailed(true);
      toast.error('日程未保存，请检查本地存储后重试', { className: severeToastClassName });
      return false;
    }
  }
  useEffect(() => {
    if (!active) return;
    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) resize(entry.contentRect.width <= 800);
    });
    observer.observe(root.current!);
    return () => observer.disconnect();
  }, [active]);
  useEffect(() => {
    if (!active) return;
    const tick = () => clock(Date.now()),
      id = setInterval(tick, 30000);

    function keydown(e: KeyboardEvent) {
      if (
        !root.current?.getClientRects().length ||
        document.querySelector('[role="dialog"],[role="alertdialog"]')
      )
        return;
      if (!root.current.contains(e.target as Node) && (!status || e.target !== document.body)) return;
      if ((e.ctrlKey || e.metaKey) && e.key === 'k') {
        e.preventDefault();
        setShortcut('search');
        toggleSide(true);
      }
    }
    tick();
    window.addEventListener('focus', tick);
    window.addEventListener('keydown', keydown);
    return () => {
      clearInterval(id);

      window.removeEventListener('focus', tick);
      window.removeEventListener('keydown', keydown);
    };
  }, [active, status, toggleSide]);
  const rows = useMemo(() => db.items.flatMap((t) => listRows(t, now, true)), [db, now]);
  const group = (id: string) => db.groups.find((g) => g.id === id)!;
  const update = (a: Item, msg = '') => {
    if (!set({ ...db, items: db.items.map((t) => (t.id === a.id ? a : t)) })) return false;
    if (msg) say(msg);
    return true;
  };
  const edit = (o: Occ) => {
    dialog({ kind: 'edit', o });
  };
  const preferred = (a: Item) => {
    const options = listRows(a, now);
    return options.find((o) => o.status === 0) || options[0] || instance(a, a.start, now);
  };
  const open = (a: Item) => edit(preferred(a));
  const create = (day: string, task: boolean, at?: number, g = filter || db.groups[0]!.id) => {
    const a = make(g, day, task);
    open(at === undefined ? a : reschedule(a, day, at));
  };
  const close = () => { dialog(null); setSaveFailed(false); };
  const remove = (o: Occ) => dialog({ kind: 'remove', o });
  const groupEdit = (g?: Group) =>
    dialog({
      kind: 'group',
      group: g || { id: uid(), name: '', pin: false, color: colors[(db.groups.length + 1) % colors.length]! },
    });
  const change = (g: Group) => set({ ...db, groups: db.groups.map((x) => (x.id === g.id ? g : x)) });
  const resetExamples = () => {
    try {
      const snapshot = { data: sampleSchedule(), writable: true };
      storeSchedule(snapshot.data, 'examples');
      clearTimeout(groupClick.current);
      commit(snapshot);
      select('');
      search('');
      choose(0);
      date(today());
      close();
      chooseColor(undefined);
      hide(Object.fromEntries(snapshot.data.groups.map((g, i) => [g.id, i !== 0])));
    } catch {
      toast.error('无法重置模拟数据，请检查本地存储', { className: severeToastClassName });
    }
  };
  const collapse = (id: string) => hide((prev) => ({ ...prev, [id]: !prev[id] }));
  const narrow = () => {
    if (compact) toggleSide(false);
  };
  const focusGroup = (id: string) => {
    select(id === filter ? '' : id);
    hide((prev) => ({ ...prev, groups: false }));
    search('');
    narrow();
  };
  const go = (d: string) => {
    date(d);
    setRail(false);
    switchView('日');
  };
  const flip = (delta: number) =>
    date(view === '月' ? month(anchor, delta) : shift(anchor, delta * (view === '日' ? 1 : 7)));
  const save = (items: Item[], a: Item, msg: string) => {
    if (!set({ ...db, items })) return false;
    close();
    search('');
    if (filter && filter !== a.group) select(a.group);
    hide({ ...fold, [a.group]: false, groups: false });
    const row = listRows(a, Date.now()).sort(
      (x, y) => [0, 2, 1].indexOf(x.status) - [0, 2, 1].indexOf(y.status),
    )[0];
    if (a.task && row) choose(row.status);
    if (row?.date && !db.items.some((t) => t.id === a.id && sameSeries(t, a))) date(row.date);
    if (!a.task && view === '看板') switchView('日程');
    say(msg);
    narrow();
  };
  const pinTask = (a: Item) => update({ ...a, pin: !a.pin }, a.pin ? '已取消置顶' : '待办已置顶');
  const addChild = (a: Item) => open({ ...make(a.group, ''), parent: a.id });

  const actions = (target: Group | Occ): Action[] => {
    const pick = (rect: DOMRect) =>
      chooseColor({
        kind: 'item' in target ? 'item' : 'group',
        id: 'item' in target ? target.item.id : target.id,
        x: rect.left + rect.width / 2,
        y: rect.top + rect.height / 2,
      });
    if (!('item' in target)) {
      const g = target;
      return [
        { label: '新建待办', icon: <Plus />, run: () => create(anchor, true, undefined, g.id) },
        { label: '新建日程', icon: <CalendarDays />, run: () => create(anchor, false, undefined, g.id) },
        {
          label: filter === g.id ? '取消分组筛选' : '仅查看此分组',
          icon: <ListFilter />,
          run: () => focusGroup(g.id),
        },
        {
          label: g.pin ? '取消置顶' : '置顶分组',
          icon: g.pin ? <PinOff /> : <Pin />,
          run: () => change({ ...g, pin: !g.pin }),
        },
        { label: '编辑分组', icon: <SquarePen />, run: () => groupEdit(g) },
        { label: '更改颜色', icon: <Palette />, run: pick },
        {
          label: '删除分组',
          icon: <Trash2 />,
          destructive: true,
          disabled: lockedGroup(db, g),
          run: () => dialog({ kind: 'groupRemove', group: g }),
        },
      ];
    }
    const o = target,
      a = o.item;
    const result: Action[] = [
      { label: o.slot.task ? '编辑待办' : '编辑日程', icon: <SquarePen />, run: () => edit(o) },
    ];
    if (o.slot.task)
      result.push({
        label: o.status === 1 ? '标记为未完成' : '标记为已完成',
        icon: <Check />,
        run: () => update(progress(o, o.status === 1 ? 0 : 2)),
      });
    if (a.task)
      result.push(
        { label: '添加子任务', icon: <Plus />, disabled: level(db.items, a.id) >= 3, run: () => addChild(a) },
        { label: a.pin ? '取消置顶' : '置顶待办', icon: a.pin ? <PinOff /> : <Pin />, run: () => pinTask(a) },
      );
    result.push({ label: '更改颜色', icon: <Palette />, run: pick });
    result.push({
      label: '创建副本',
      icon: <Copy />,
      run: () => {
        const copies = copyTree(db.items, a);
        save([...db.items, ...copies], copies[0]!, '已创建副本');
      },
    });
    if (a.repeat.freq)
      result.push({
        label: '跳过本次',
        icon: <CalendarRange />,
        run: () => update({ ...a, skip: [...new Set([...a.skip, o.key])] }, '已跳过本次'),
      });
    result.push({ label: '移入回收站', icon: <Trash2 />, destructive: true, run: () => remove(o) });
    return result;
  };
  const rowItem = (o: Occ, flat = false) => {
    const a = o.item;
    const label = a.repeat.freq === 'hour' ? (o.slot.all ? '全天' : o.slot.from) + ' ' + a.title : a.title;
    return (
      <RowMenu target={o} key={occKey(o)}>
        <div
          data-entry={a.id}
          className={
            'taskRow split-pane-list-item ' +
            (allDayTask(o) ? 'striped ' : '') +
            (o.status === 2 ? 'late' : '')
          }
          style={{ ...tint(db, a), paddingLeft: flat ? 6 : (level(db.items, a.id) - 1) * 13 + 6 }}
        >
          {!flat && a.parent && <CornerDownRight size={12} />}
          <Dot o={o} update={update} />
          <button
            className={'rowName grow ' + (o.status === 1 ? 'strike' : '')}
            title={label + (o.date ? ' · ' + o.date : '')}
            onClick={() => edit(o)}
          >
            {label}
          </button>
          {o.date && <time>{short(o.date)}</time>}
          {a.repeat.freq && <Repeat2 size={13} />}
          <Priority value={a.priority} marker />
          <RowActions target={o} />
        </div>
      </RowMenu>
    );
  };
  useLayoutEffect(() => {
    if (!revealGroup) return;
    const heading = root.current?.querySelector<HTMLButtonElement>(
      `.sideScroll .group [data-color-group="${CSS.escape(revealGroup)}"] .groupTitle`,
    );
    heading?.focus({ preventScroll: true });
    heading?.scrollIntoView({ block: 'start' });
    setRevealGroup(undefined);
  }, [revealGroup]);
  const groupTitleActions = (id: string, shortcut = false) => ({
    'aria-pressed': filter === id,
    'aria-expanded': !fold.groups && !fold[id],
    onClick(e: MouseEvent<HTMLButtonElement>) {
      // Defer pointer filtering so double-clicking can expand without closing the drawer.
      clearTimeout(groupClick.current);
      if (e.detail === 0) focusGroup(id);
      else if (e.detail === 1) groupClick.current = window.setTimeout(() => focusGroup(id), 320);
    },
    onDoubleClick() {
      clearTimeout(groupClick.current);
      if (!shortcut) return collapse(id);
      search('');
      hide((prev) => ({ ...prev, groups: false, [id]: false }));
      setRevealGroup(id);
    },
  });
  const groupButton = (g: Group) => (
    <RowMenu target={g}>
      <div
        className="groupHead split-pane-list-item"
        data-state={filter === g.id ? 'selected' : undefined}
        data-color-group={g.id}
      >
        <button className="groupTitle grow" {...groupTitleActions(g.id, true)}>
          <Folder color={g.color} size={16} />
          <span>{g.name}</span>
        </button>
        <RowActions target={g} add={() => create(anchor, true, undefined, g.id)} />
      </div>
    </RowMenu>
  );
  const skipped = db.items.flatMap((a) => a.skip.map((date) => ({ a, date })));
  const pins = db.groups.filter((g) => g.pin),
    stars = db.items.filter((t) => t.pin && t.task);
  const q = query.trim().toLowerCase();
  const found = db.items.filter((t) =>
    (t.title + ' ' + t.body + ' ' + group(t.group).name).toLowerCase().includes(q),
  );
  const items = db.items.filter((t) => !filter || t.group === filter);
  const nav = (id: string, title: string, icon: ReactNode) => (
    <button
      className="sectionTitle"
      data-section={id}
      onClick={(e) => {
        if (e.detail < 2) collapse(id);
      }}
      aria-expanded={!fold[id]}
    >
      {icon}
      {title}
      <ChevronDown className={fold[id] ? 'closed' : ''} />
    </button>
  );
  const groupRows = (g: Group) => {
    const list = rows.filter((o) => o.item.group === g.id);
    const tree = (id: string): Item[] =>
      db.items.filter((t) => t.group === g.id && t.parent === id).flatMap((t) => [t, ...tree(t.id)]);
    const visible = tree('').flatMap((t) => list.filter((o) => o.item === t && o.status === current));
    return (
      <div key={g.id} className="group">
        <RowMenu target={g}>
          <div
            className="groupHead split-pane-list-item"
            data-state={filter === g.id ? 'selected' : undefined}
            data-color-group={g.id}
          >
            <button
              aria-expanded={!fold[g.id]}
              title={(fold[g.id] ? '展开 ' : '折叠 ') + g.name}
              onClick={(e) => {
                if (e.detail < 2) collapse(g.id);
              }}
            >
              <ChevronDown className={fold[g.id] ? 'closed' : ''} />
            </button>
            <button
              className="groupTitle grow"
              title={'单击筛选，双击展开或折叠 ' + g.name}
              {...groupTitleActions(g.id)}
            >
              <Folder size={17} color={g.color} fill={'color-mix(in srgb,' + g.color + ' 14%,transparent)'} />
              <span>{g.name}</span>
            </button>
            <small className="count" title="分组内的待办与日程">
              {db.items.filter((t) => t.group === g.id).length}
            </small>
            <RowActions target={g} add={() => create(anchor, true, undefined, g.id)} />
          </div>
        </RowMenu>
        {!fold[g.id] && (
          <>
            {visible.length ? (
              visible.map((o) => rowItem(o))
            ) : (
              <div className="quiet">暂无{tabs[current]}的待办</div>
            )}
          </>
        )}
      </div>
    );
  };
  const [railOpen, setRail] = useState(restored?.rail ?? false);
  useWorkspaceTabLease('/schedule', !!layer && (layer.kind !== 'edit' || !draft || saveFailed || !writable));
  usePageMetadata<PlannerHandoff>('/schedule', 'position', {
    source, view, anchor, filter, fold, status: current, sidebar: wideSidebar,
    sidebarWidth: typeof sidebarWidth === 'number' ? sidebarWidth : null, rail: railOpen, query,
    edit: layer?.kind === 'edit' && !saveFailed && writable ? draft : null,
  });
  const dayItems = items
    .flatMap((a) => between(a, anchor, anchor, now))
    .filter((o) => o.slot.all || o.last !== anchor || o.slot.to !== '00:00');
  const dayTasks = dayItems
    .filter((o) => o.slot.task)
    .sort((a, b) => Number(b.slot.all) - Number(a.slot.all) || a.slot.from.localeCompare(b.slot.from));
  const switcher = (
    <nav className="switcher ui-segments" aria-label="切换视图">
      {views.map((v) => (
        <button
          key={v}
          aria-pressed={view === v}
          onClick={() => {
            setRail(false);
            switchView(v);
          }}
        >
          {v}
        </button>
      ))}
    </nav>
  );
  const addMenu = (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button title="新建" aria-label="新建" className="schedule-toolbar-icon">
          <Plus />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent className="schedule-menu" align="end">
        <DropdownMenuItem onSelect={() => create(anchor, true)}>
          <ListChecks />
          新建待办
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => create(anchor, false)}>
          <CalendarDays />
          新建日程
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => groupEdit()}>
          <FolderPlus />
          新建分组
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
  const sidebarButton = (
    <button
      className="schedule-toolbar-icon"
      title="切换侧栏"
      aria-label="切换侧栏"
      aria-expanded={sidebar}
      onClick={() => toggleSide(!sidebar)}
    >
      {sidebar ? <PanelLeftClose size={19} /> : <PanelLeftOpen size={19} />}
    </button>
  );
  const iconRail = (
    <nav className="schedule-icon-rail" aria-label="日程侧栏" inert={compact && drawer}>
      {sidebarButton}
      <button title="搜索待办和日程" onClick={() => reveal('search')}>
        <Search />
      </button>
      <button title="置顶" onClick={() => reveal('pinned')}>
        <Pin />
      </button>
      <button title="分组集合" onClick={() => reveal('groups')}>
        <Folder />
      </button>
      <button title="当日待办" onClick={() => reveal('tasks')}>
        <ListChecks />
      </button>
      <button title="回收站" onClick={() => dialog({ kind: 'trash' })}>
        <Trash2 />
      </button>
    </nav>
  );
  const moreMenu = (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button className="schedule-toolbar-icon" title="更多操作" aria-label="更多操作">
          <Ellipsis />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent className="schedule-menu" align="end">
        <DropdownMenuItem onSelect={() => dialog({ kind: 'date' })}>
          <CalendarDays />
          跳转到日期
        </DropdownMenuItem>
        {skipped.length > 0 && (
          <DropdownMenuItem onSelect={() => dialog({ kind: 'skipped' })}>
            <RotateCcw />
            已跳过的日期
          </DropdownMenuItem>
        )}
        {examples && (
          <DropdownMenuItem onSelect={() => dialog({ kind: 'resetExamples' })}>
            <RotateCcw />
            重置模拟数据
          </DropdownMenuItem>
        )}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={() => select('')}>
          <Folder />
          所有分组{!filter && <Check />}
        </DropdownMenuItem>
        {db.groups.map((g) => (
          <DropdownMenuItem key={g.id} onSelect={() => focusGroup(g.id)}>
            <Folder color={g.color} />
            {g.name}
            {g.id === filter && <Check />}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
  const arrows = (
    <div className="arrows">
      <button title="上一个周期" onClick={() => flip(-1)}>
        <ChevronLeft />
      </button>
      <button
        onClick={() => {
          date(today());
          setRail(false);
        }}
      >
        今天
      </button>
      <button title="下一个周期" onClick={() => flip(1)}>
        <ChevronRight />
      </button>
    </div>
  );
  const filterTag = filter && (
    <button className="filterTag" title="取消分组筛选" onClick={() => select('')}>
      {group(filter)?.name}
      <X size={14} />
    </button>
  );
  const board = db.board || defaultBoard;
  const newCard = (id: string) => {
    const a = make(filter || db.groups[0]!.id, anchor);
    open(moveCard(instance(a, anchor, now), board.mode, id));
  };
  const sideContent = (
    <aside>
      <div className="sideBrand">
        <CalendarCheck size={21} />
        我的日历 {sidebarButton}
      </div>
      <div className="search">
        <Search />
        <input
          ref={input}
          aria-label="搜索"
          value={query}
          placeholder="搜索待办和日程"
          onChange={(e) => search(e.target.value)}
          onKeyDown={(e) => {
            if (
              !root.current?.getClientRects().length ||
              document.querySelector('[role="dialog"],[role="alertdialog"]')
            )
              return;
            if (!root.current.contains(e.target as Node) && (!status || e.target !== document.body)) return;
            if (e.key === 'Escape') search('');
          }}
        />
        {query ? (
          <button title="清空搜索" aria-label="清空搜索" onClick={() => search('')}>
            <X />
          </button>
        ) : (
          <kbd>Ctrl K</kbd>
        )}
      </div>
      {q ? (
        <div className="sideScroll">
          <h4>搜索结果</h4>
          {db.groups
            .filter((g) => g.name.toLowerCase().includes(q))
            .map((g) => (
              <div key={g.id}>{groupButton(g)}</div>
            ))}
          {found.map((a) => (
            <RowMenu target={preferred(a)} key={a.id}>
              <button data-entry={a.id} className="result" onClick={() => open(a)}>
                {a.task ? <ListChecks /> : <CalendarDays />}
                <span>
                  {a.title}
                  <small>
                    {group(a.group).name} · {a.start || '未排期'}
                  </small>
                </span>
                {a.task && <Priority value={a.priority} marker />}
              </button>
            </RowMenu>
          ))}
          {!found.length && <div className="quiet">没有匹配的任务或日程</div>}
        </div>
      ) : (
        <>
          <div className="sidebar-fixed">
            <div className="pinned-section">
              {nav('pinned', '置顶', <Pin size={14} />)}
              {!fold.pinned && (
                <div className="pins">
                  {pins.map((g) => (
                    <div key={g.id}>{groupButton(g)}</div>
                  ))}
                  {stars.map((a) => rowItem(preferred(a), true))}
                  {!pins.length && !stars.length && <div className="quiet">暂无置顶</div>}
                </div>
              )}
            </div>
            <div className="row groupNav">
              {nav('groups', '分组集合', null)}
              <button title="新建分组" onClick={() => groupEdit()}>
                <Plus />
              </button>
            </div>
            {!fold.groups && (
              <Tabs.Root value={String(current)} onValueChange={value => {
                choose(Number(value));
                root.current?.querySelector('.sideScroll')?.scrollTo(0, 0);
              }}>
                <Tabs.List className="tabs ui-segments" aria-label="分组集合待办状态">
                  {tabs.map((title, index) => (
                    <Tabs.Trigger key={title} value={String(index)}>
                      {title}
                      <small>{rows.filter(item => item.status === index).length}</small>
                    </Tabs.Trigger>
                  ))}
                </Tabs.List>
              </Tabs.Root>
            )}
          </div>
          <div className="sideScroll">
            {!fold.groups && db.groups.map(groupRows)}

            <div className="row tasksHead">
              {nav(
                'tasks',
                anchor === today() ? '今日待办' : +anchor.slice(5, 7) + '月' + +anchor.slice(-2) + '日待办',
                null,
              )}
              <small>
                {dayTasks.filter((o) => o.status === 1).length} / {dayTasks.length}
              </small>
              <button title="添加当日待办" onClick={() => create(anchor, true)}>
                <Plus />
              </button>
            </div>
            {!fold.tasks && (
              <div className="daily">
                {dayTasks.map((o) => rowItem(o, true))}
                {!dayTasks.length && (
                  <button className="quiet" onClick={() => create(anchor, true)}>
                    <Plus />
                    添加待办
                  </button>
                )}
              </div>
            )}
          </div>
        </>
      )}
      <div className="sideBottom">
        <button className="trashNav" onClick={() => dialog({ kind: 'trash' })}>
          <Trash2 />
          回收站<small>{db.trash.length}</small>
        </button>
      </div>
    </aside>
  );
  return (
    <section ref={root} className="planner-page planner-scope split-pane-page" data-ready={writable}>
      {status &&
        createPortal(
          <span>
            {anchor} · {dayTasks.length} 项待办 · {dayItems.length - dayTasks.length} 项日程
          </span>,
          status.left,
        )}
      <ScheduleActions.Provider value={actions}>
        <div className={'shell ' + (sidebar ? '' : 'hideSide')}>
          {compact && drawer && (
            <>
              <button aria-label="关闭侧栏" className="scrim" onClick={() => setDrawer(false)} />
              {sideContent}
            </>
          )}
          <ResizablePanelGroup
            orientation="horizontal"
            className="schedule-layout"
            onLayoutChanged={(_, { isUserInteraction }) => {
              const side = panel.current;
              if (compact || !isUserInteraction || !side || !side.getSize().inPixels) return;
              setWideSidebar(!side.isCollapsed());
              if (!side.isCollapsed()) setSidebarWidth(Math.round(side.getSize().inPixels));
            }}
          >
            <ResizablePanel
              id="schedule-sidebar"
              panelRef={panel}
              collapsible
              collapsedSize="3rem"
              defaultSize={wideSidebar ? sidebarWidth : '3rem'}
              minSize="14rem"
              maxSize={compact ? '100%' : '45%'}
              groupResizeBehavior="preserve-pixel-size"
            >
              {!compact && wideSidebar ? sideContent : iconRail}
            </ResizablePanel>
            <ResizableHandle disabled={compact} aria-label="调整日程侧栏宽度" />
            <ResizablePanel id="schedule-content">
              <div className="workspace classic">
                <header className="topbar">
                  <div className="topLeft">
                    <h1>
                      {view === '看板' ? (
                        '任务看板'
                      ) : (
                        <>
                          {anchor.slice(0, 4)}年{local(anchor).getMonth() + 1}月
                          {view === '日' && +anchor.slice(-2) + '日'}
                        </>
                      )}
                    </h1>
                    {view === '日' && (
                      <button
                        className="railToggle"
                        aria-pressed={railOpen}
                        title="切换小月历"
                        onClick={() => setRail(!railOpen)}
                      >
                        <CalendarDays />
                      </button>
                    )}
                    {view !== '看板' && arrows}
                  </div>
                  {switcher}
                  <div className="topRight">
                    {examples && (
                      <span className="sample-indicator">
                        <TestTubeDiagonal size={14} aria-hidden="true" />
                        <span>模拟数据</span>
                      </span>
                    )}
                    {filterTag}
                    {addMenu}
                    {moreMenu}
                  </div>
                </header>
                {!writable && <div role="alert">日程数据无法读取。已保留原始数据，当前无法保存更改。</div>}
                <Calendar
                  {...{
                    db,
                    items,
                    view,
                    anchor,
                    now,
                    open: edit,
                    remove,
                    create,
                    update,
                    go,
                    rows,
                    board,
                    newCard,
                    railOpen,
                  }}
                  setBoard={(board) => {
                    if (!set({ ...db, board })) return false;
                    if (board.mode === (db.board || defaultBoard).mode) say('已更新看板');
                    return true;
                  }}
                />
              </div>
            </ResizablePanel>
          </ResizablePanelGroup>
          {quick && quickItem && (
            <Blossom
              anchor={quick}
              color={itemColor(db, quickItem)}
              onPick={(color) => update({ ...quickItem, color })}
              close={() => chooseColor(undefined)}
              action={{ label: '跟随分组', run: () => update({ ...quickItem, color: '' }) }}
            />
          )}
          {quick && quickGroup && (
            <Blossom
              anchor={quick}
              color={quickGroup.color}
              onPick={(color) => change({ ...quickGroup, color })}
              close={() => chooseColor(undefined)}
              action={{ label: '编辑分组', run: () => groupEdit(quickGroup) }}
            />
          )}
          {layer?.kind === 'edit' && (
            <Editor
              key={layer.o.item.id}
              recovered={layer.draft ?? null}
              checkpoint={setDraft}
              {...{ db, occ: layer.o, close, save, remove, open }}
              skip={(o) => {
                if (!update({ ...o.item, skip: [...new Set([...o.item.skip, o.key])] }, '已跳过本次')) return;
                close();
              }}
            />
          )}
          {layer?.kind === 'group' && (
            <GroupForm
              db={db}
              g={layer.group}
              close={close}
              save={(g) => {
                if (group(g.id)) {
                  if (!change(g)) return;
                } else {
                  if (!set({ ...db, groups: [g, ...db.groups] })) return false;
                  hide({ ...fold, groups: false });
                  search('');
                  root.current?.querySelector('.sideScroll')?.scrollTo(0, 0);
                  toggleSide(true);
                }
                close();
                say('已保存分组');
              }}
              remove={() => dialog({ kind: 'groupRemove', group: layer.group })}
            />
          )}
          {layer?.kind === 'groupRemove' && (
            <Confirm
              close={close}
              label="删除分组"
              description={'确定删除空分组「' + layer.group.name + '」？'}
              action={() => {
                if (!set({ ...db, groups: db.groups.filter((g) => g.id !== layer.group.id) })) return false;
                if (filter === layer.group.id) select('');
                close();
              }}
            />
          )}
          {layer?.kind === 'remove' && (
            <Confirm
              close={close}
              label="移入回收站"
              description={
                '「' +
                layer.o.item.title +
                '」' +
                (layer.o.item.repeat.freq ? '的整个重复系列' : '') +
                (descendants(db.items, layer.o.item.id).length ? '及其所有子任务' : '') +
                '将移入回收站，可以恢复。'
              }
              action={() => {
                if (!set(trash(db, layer.o.item))) return false;
                close();
                say('已移入回收站');
              }}
            />
          )}
          {layer?.kind === 'trash' && (
            <Modal title="回收站" close={close}>
              <div className="scroll bin">
                {db.trash.length ? (
                  db.trash.map((b) => (
                    <div key={b.id} className="row">
                      <div className="grow">
                        {b.items[0]!.title}
                        <small>
                          {group(b.items[0]!.group).name} · {b.at} · 共 {b.items.length} 项
                        </small>
                      </div>
                      <button
                        title="恢复"
                        onClick={() => {
                          if (!set(restore(db, b))) return false;
                          say('已恢复到原分组');
                        }}
                      >
                        <RotateCcw />
                        恢复
                      </button>
                      <button title="彻底删除" className="red" onClick={() => dialog({ kind: 'purge', b })}>
                        <Trash2 />
                      </button>
                    </div>
                  ))
                ) : (
                  <p>回收站为空</p>
                )}
              </div>
              <footer className="dialog-actions">
                <button className="red" disabled={!db.trash.length} onClick={() => dialog({ kind: 'purge' })}>
                  清空回收站
                </button>
                <div className="spacer" />
                <button className="button button--secondary" onClick={close}>
                  关闭
                </button>
              </footer>
            </Modal>
          )}
          {layer?.kind === 'skipped' && (
            <Modal title="已跳过的日期" close={close}>
              <div className="scroll bin">
                {skipped.map(({ a, date: d }) => (
                  <div key={a.id + d} className="row">
                    <div className="grow">
                      {a.title}
                      <small>
                        {d.replace('T', ' ')} · {group(a.group).name}
                      </small>
                    </div>
                    <button
                      onClick={() => {
                        update({ ...a, skip: a.skip.filter((s) => s !== d) }, '已恢复该次安排');
                        date(a.overrides?.[d]?.start || d.slice(0, 10));
                        if (skipped.length === 1) close();
                      }}
                    >
                      <RotateCcw />
                      恢复本次
                    </button>
                  </div>
                ))}
              </div>
            </Modal>
          )}
          {layer?.kind === 'purge' && (
            <Confirm
              label="彻底删除"
              close={() => dialog({ kind: 'trash' })}
              description={
                '永久删除' +
                (layer.b ? '「' + layer.b.items[0]!.title + '」及所含子任务' : '回收站中的全部内容') +
                '？此操作无法撤销。'
              }
              action={() => {
                if (!set({ ...db, trash: layer.b ? db.trash.filter((b) => b !== layer.b) : [] }))
                  return false;
                dialog({ kind: 'trash' });
              }}
            />
          )}
          {layer?.kind === 'date' && (
            <Modal title="跳转到日期" small close={close}>
              <div className="groupForm">
                <ScheduleDate
                  label="跳转到日期"
                  dismiss={close}
                  value={anchor}
                  onChange={(value) => {
                    date(value);
                    if (view === '看板') switchView('日程');
                    close();
                  }}
                />
              </div>
            </Modal>
          )}
          {layer?.kind === 'resetExamples' && (
            <ConfirmDialog
              open
              title="重置模拟数据？"
              description="将用本周的新示例替换当前模拟数据。个人日程不受影响。"
              confirmLabel="重置模拟数据"
              onOpenChange={(v) => {
                if (!v) close();
              }}
              onConfirm={resetExamples}
            />
          )}
        </div>
      </ScheduleActions.Provider>
    </section>
  );
}
function Confirm({
  label,
  description,
  close,
  action,
}: {
  label: string;
  description: string;
  close: () => void;
  action: () => void;
}) {
  return (
    <ConfirmDialog
      open
      title={label}
      description={description}
      confirmLabel={label}
      onOpenChange={(open) => {
        if (!open) close();
      }}
      onConfirm={action}
    />
  );
}
function lockedGroup(db: Data, g: Group) {
  return (
    db.groups.length === 1 ||
    db.items.some((t) => t.group === g.id) ||
    db.trash.some((b) => b.items.some((t) => t.group === g.id))
  );
}
function GroupForm({
  g,
  db,
  close,
  save,
  remove,
}: {
  g: Group;
  db: Data;
  close: () => void;
  save: (x: Group) => void;
  remove: () => void;
}) {
  const [a, set] = useState(g),
    [error, warn] = useState('');
  const locked = lockedGroup(db, g);
  return (
    <Modal title={g.name ? '编辑分组' : '新建分组'} close={close} dirty={a !== g} small>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (
            !a.name.trim() ||
            db.groups.some(
              (group) => group.id !== g.id && group.name.toLowerCase() === a.name.trim().toLowerCase(),
            )
          )
            return warn('分组名称不能为空或重复');
          save({ ...a, name: a.name.trim() });
        }}
      >
        <div className="groupForm">
          <input
            aria-label="分组名称"
            placeholder="分组名称"
            value={a.name}
            maxLength={32}
            onChange={(e) => set({ ...a, name: e.target.value })}
          />
          <ColorChoices value={a.color} onPick={(color) => set({ ...a, color })} />
          <label>
            <Switch aria-label="置顶分组" checked={a.pin} onCheckedChange={(pin) => set({ ...a, pin })} />
            置顶分组
          </label>
          {g.name && locked && <small>仅可删除空分组，含回收站内容，并需保留至少一个分组。</small>}
          {error && <div role="alert">{error}</div>}
        </div>
        <footer className="dialog-actions">
          {g.name && (
            <button type="button" title="删除分组" className="red" disabled={locked} onClick={remove}>
              <Trash2 />
            </button>
          )}
          <div className="spacer" />
          <button className="button button--secondary" type="button" onClick={close}>
            取消
          </button>
          <button type="submit" className="button button--primary">
            保存
          </button>
        </footer>
      </form>
    </Modal>
  );
}
