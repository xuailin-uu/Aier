import { useWorkspaceActivity } from '../../lib/workspace-resources';
import { flushSync } from 'react-dom';
import { Priority } from './Editor';
import { RowMenu } from './Actions';
import { useState, useEffect, useLayoutEffect, useMemo, useRef, type CSSProperties, type DragEvent } from 'react';
import { Check, Plus, Trash2, Repeat2, CalendarDays, ChevronLeft, ChevronRight } from 'lucide-react';
import {
  between,
  month,
  instance,
  type BoardSettings,
  flags,
  itemColor,
  allDayTask,
  week,
  weekday,
  monday,
  shift,
  mins,
  time,
  pad,
  today,
  progress,
  transfer,
  place,
  type Data,
  type Item,
  type Occ,
} from './model';
import { Board } from './Board';
export type Screen = {
  db: Data;
  items: Item[];
  view: string;
  anchor: string;
  now: number;
  open: (o: Occ) => void;
  remove: (o: Occ) => void;
  create: (day: string, task: boolean, at?: number) => void;
  update: (a: Item, msg?: string) => void;
  go: (s: string) => void;
  railOpen: boolean;
  board: BoardSettings;
  setBoard: (b: BoardSettings) => boolean;
  newCard: (column: string) => void;
  rows: Occ[];
};
export const tint = (db: Data, a: Item) =>
  ({
    '--accent': itemColor(db, a),
    '--flag': flags[a.priority],
  }) as CSSProperties;
export const toggle = (o: Occ, update: Screen['update']) => update(progress(o, o.status === 1 ? 0 : 2));
export function Dot({ o, update }: { o: Occ; update: Screen['update'] }) {
  return o.slot.task ? (
    <button
      className={'dot ' + (o.status === 1 ? 'complete' : '')}
      aria-label={(o.status === 1 ? '重新打开 ' : '完成 ') + o.item.title}
      aria-pressed={o.status === 1}
      onClick={() => toggle(o, update)}
    >
      {o.status === 1 && <Check />}
    </button>
  ) : (
    <i className="dot eventDot" />
  );
}
function Empty({ add }: { add: () => void }) {
  return (
    <div className="emptyView">
      <CalendarDays size={36} />
      <h3>这段时间没有安排</h3>
      <button className="button button--primary" onClick={add}>
        <Plus />
        新建日程
      </button>
    </div>
  );
}
export const occKey = (o: Occ) => o.item.id + '-' + o.key;
const label = (o: Occ, s: string) =>
  o.slot.all ? '全天' : (s === o.date ? o.slot.from : '00:00') + ' - ' + (s === o.last ? o.slot.to : '24:00');
const start = (o: Occ, s: string) => (o.slot.all ? -1 : o.date === s ? mins(o.slot.from) : 0);
const end = (o: Occ, s: string) => (o.last === s ? mins(o.slot.to) : 1440);
const title = (o: Occ) => (
  <span className={'eventName ' + (o.status === 1 ? 'strike' : '')}>
    <span>{o.item.title}</span>
    {o.item.repeat.freq && <Repeat2 size={13} />}
    {o.slot.task && <Priority value={o.item.priority} marker />}
  </span>
);
export function Calendar(p: Screen) {
  const { anchor, view, now, items } = p;
  if (view === '看板') return <Board {...p} />;
  const first = view === '周' ? monday(anchor) : view === '月' ? monday(anchor.slice(0, 7) + '-01') : anchor;
  const size = view === '周' || view === '日程' ? 7 : view === '月' ? 42 : 1;
  const dates = Array.from({ length: size }, (_, i) => shift(first, i));
  const occurrences = items.flatMap((t) => between(t, first, dates[size - 1]!, now));
  const days = dates.map((s) => ({
    s,
    entries: occurrences
      .filter((o) => o.date <= s && s <= o.last && (o.slot.all || end(o, s) > 0))
      .sort((a, b) => start(a, s) - start(b, s)),
  }));
  if (view === '日程')
    return (
      <div className="agenda" key={first}>
        {!occurrences.length && <Empty add={() => p.create(anchor, false)} />}
        {days
          .filter((d) => d.entries.length)
          .map(({ s, entries }) => (
            <section data-day={s} className={s === today() ? 'isToday' : ''} key={s}>
              <button className="dayNumber" title={'打开 ' + s} onClick={() => p.go(s)}>
                <b>
                  {s.slice(0, 7) === first.slice(0, 7) ? +s.slice(-2) : +s.slice(5, 7) + '/' + +s.slice(-2)}
                </b>
                周{week[weekday(s)]}
              </button>
              <div className="timeline">
                {entries.map((o) => (
                  <RowMenu target={o} key={occKey(o)}>
                    <div
                      data-entry={o.item.id}
                      className={allDayTask(o) ? 'timelineRow allDayTask' : 'timelineRow'}
                      style={tint(p.db, o.item)}
                    >
                      <time>{o.slot.all ? '全天' : label(o, s).slice(0, 5)}</time>
                      <div className="track">
                        <Dot o={o} update={p.update} />
                      </div>
                      <button
                        className={allDayTask(o) ? 'eventCard striped' : 'eventCard'}
                        onClick={() => p.open(o)}
                      >
                        <span>{label(o, s)}</span>
                        {title(o)}
                      </button>
                    </div>
                  </RowMenu>
                ))}
              </div>
            </section>
          ))}
      </div>
    );
  if (view === '月')
    return (
      <div className="month">
        {week.map((d) => (
          <strong key={d}>周{d}</strong>
        ))}
        {days.map(({ s, entries }) => (
          <div
            key={s}
            data-current={s === today()}
            className={'monthCell ' + (s.slice(0, 7) === anchor.slice(0, 7) ? '' : 'muted')}
            onDragOver={(e) => e.preventDefault()}
            onDrop={(e) => drop(e, p, s)}
          >
            <div className="dateLine">
              <button title={'新建日程 ' + s} onClick={() => p.create(s, false)}>
                <Plus size={14} />
              </button>
              <button
                title={'查看 ' + s}
                className={s === today() ? 'dateToday' : ''}
                onClick={() => p.go(s)}
              >
                {s.endsWith('-01') ? +s.slice(5, 7) + '月1日' : +s.slice(-2)}
              </button>
            </div>
            {entries.slice(0, 3).map((o) => (
              <Entry key={occKey(o)} p={p} o={o} s={s} context="monthEntry" />
            ))}
            {entries.length > 3 && (
              <button className="extra" onClick={() => p.go(s)}>
                另 {entries.length - 3} 项
              </button>
            )}
          </div>
        ))}
      </div>
    );
  return <Grid {...p} days={days} />;
}
const dragToken = (o: Occ, resize = false) => (resize ? 'resize:' : 'move:') + o.item.id + ':' + o.key;
function drag(e: DragEvent, o: Occ, resize = false) {
  e.dataTransfer.setData('text/plain', dragToken(o, resize));
  e.dataTransfer.effectAllowed = 'move';
  e.stopPropagation();
}
function proposal(p: Screen, token: string, day: string, target: 'date' | 'all' | number) {
  const [mode, id, ...parts] = token.split(':');
  const key = parts.join(':');
  const a = p.items.find((t) => t.id === id);
  if (!a || !mode || !['resize', 'move'].includes(mode) || !key) return;
  const format = a.repeat.freq === 'hour' ? /^\d{4}-\d{2}-\d{2}T(?:[01]\d|2[0-3]):[0-5]\d$/ : /^\d{4}-\d{2}-\d{2}$/;
  if (a.repeat.freq ? !format.test(key) : key !== 'once') return;
  const source = instance(a, a.repeat.freq ? key : a.start, p.now);
  let result: Item;
  if (mode === 'resize') {
    if (typeof target !== 'number' || day !== source.date || source.slot.all || source.last !== day) return;
    const m = Math.min(1440, Math.max(target + 30, mins(source.slot.from) + 30));
    result = place(a, key, { ...source.slot, end: m === 1440 ? shift(day, 1) : day, to: time(m) });
  } else {
    result = transfer(
      source,
      day,
      target,
      p.db.items.some((t) => t.parent === id),
    );
  }
  return instance(result, result.repeat.freq ? key : result.start, p.now);
}
function drop(e: DragEvent, p: Screen, s: string, target: 'date' | 'all' | number = 'date') {
  e.preventDefault();
  const token = e.dataTransfer.getData('text/plain');
  const o = proposal(p, token, s, target);
  if (!o) return;
  const message =
    target === 'all'
      ? '已移至全天'
      : token.startsWith('resize:')
        ? '已调整时长'
        : target === 'date'
          ? '已调整日期'
          : '已排至 ' + o.slot.from;
  p.update(o.item, message + (o.item.repeat.freq ? ' · 仅本次' : ''));
}
const rangeAt = (e: DragEvent) =>
  Math.max(
    0,
    Math.min(
      1410,
      Math.floor(
        ((e.clientY - e.currentTarget.getBoundingClientRect().top) /
          e.currentTarget.getBoundingClientRect().height) *
          48,
      ) * 30,
    ),
  );
// Assign lanes to the entire intersecting cluster so long events never overlap shorter neighbours.
function lanesFor(timed: Occ[], s: string) {
  const positions = new Map<Occ, { index: number; total: number }>();
  let cluster: Occ[] = [],
    ends: number[] = [];
  function flush() {
    for (const o of cluster) positions.get(o)!.total = ends.length;
    cluster = [];
    ends = [];
  }
  for (const o of timed) {
    const begin = start(o, s);
    if (ends.every((t) => t <= begin)) flush();
    let index = ends.findIndex((t) => t <= begin);
    if (index < 0) index = ends.length;
    ends[index] = end(o, s);
    positions.set(o, { index, total: 1 });
    cluster.push(o);
  }
  flush();
  return positions;
}
function palette(db: Data, a: Item) {
  return { '--bar': itemColor(db, a) } as CSSProperties & { '--bar': string };
}
type Day = { s: string; entries: Occ[] };
function Entry({
  p,
  o,
  s,
  context,
}: {
  p: Screen;
  o: Occ;
  s: string;
  context: 'monthEntry' | 'allEntry' | 'sideEntry';
}) {
  const striped = allDayTask(o);
  return (
    <RowMenu target={o}>
      <div
        data-entry={o.item.id}
        data-token={dragToken(o)}
        className={context + ' calEntry ' + (striped ? 'striped' : 'solid')}
        style={palette(p.db, o.item)}
        draggable={context !== 'sideEntry'}
        onDragStart={(e) => drag(e, o)}
      >
        {(striped || (context === 'monthEntry' && o.slot.task)) && <Dot o={o} update={p.update} />}
        <button className="entryText" title={o.item.title} onClick={() => p.open(o)}>
          {title(o)}
          {!o.slot.all && <time>{context === 'monthEntry' ? label(o, s).slice(0, 5) : label(o, s)}</time>}
        </button>
        {context === 'allEntry' && (
          <button className="deleteAll" title={'删除 ' + o.item.title} onClick={() => p.remove(o)}>
            <Trash2 size={14} />
          </button>
        )}
      </div>
    </RowMenu>
  );
}
const visibleWeeks = 6;
const bufferDays = visibleWeeks * 7;
function Mini({
  selected,
  db,
  items,
  now,
  onPick,
}: {
  selected: string;
  db: Data;
  items: Item[];
  now: number;
  onPick: (d: string) => void;
}) {
  const activeView = useWorkspaceActivity();
  const scroll = useRef<HTMLDivElement>(null);
  const [first, setFirst] = useState(() => monday(selected.slice(0, 7) + '-01'));
  const [cursor, setCursor] = useState(selected.slice(0, 7));
  const jump = (date: string) => {
    setFirst(monday(date.slice(0, 7) + '-01'));
    setCursor(date.slice(0, 7));
    const el = scroll.current;
    if (el) el.scrollTop = el.clientHeight;
  };
  useLayoutEffect(() => {
    if (!activeView) return;
    const el = scroll.current;
    if (!el) return;
    const syncHeight = () => {
      if (el.clientHeight) el.scrollTop = el.clientHeight;
    };
    const observer = new ResizeObserver(syncHeight);
    observer.observe(el);
    return () => observer.disconnect();
  }, [activeView]);
  useLayoutEffect(() => {
    const el = scroll.current;
    const button = el?.querySelector<HTMLElement>('[aria-pressed="true"]');
    const cell = button?.getBoundingClientRect();
    const viewport = el?.getBoundingClientRect();
    if (!cell || !viewport || cell.top < viewport.top || cell.bottom > viewport.bottom) {
      jump(selected);
    } else {
      setCursor(selected.slice(0, 7));
    }
  }, [selected]);

  // Keep one viewport on either side. Rebase by whole weeks and preserve partial scroll offsets.
  const start = shift(first, -bufferDays);
  const weeks = useMemo(() => {
    const last = shift(start, bufferDays * 3 - 1);
    const occ = items.flatMap((a) => between(a, start, last, now));
    return Array.from({ length: visibleWeeks * 3 }, (_, w) =>
      Array.from({ length: 7 }, (_, i) => {
        const d = shift(start, w * 7 + i);
        const entries = occ.filter((o) => o.date <= d && d <= o.last && (o.slot.all || end(o, d) > 0));
        const marks = [...new Set(entries.map((o) => itemColor(db, o.item)))].slice(0, 4);
        return { d, marks };
      }),
    );
  }, [db, items, now, start]);
  const selectedWeek = monday(selected);
  const currentDay = today();
  // A single tab stop prevents continuous scrolling from trapping keyboard navigation.
  const tabDay = selected.startsWith(cursor) ? selected : cursor + '-01';
  return (
    <div className="mini">
      <div className="row">
        <button title="上个月" onClick={() => jump(month(cursor + '-01', -1))}>
          <ChevronLeft />
        </button>
        <strong>
          {cursor.slice(0, 4)}年{+cursor.slice(5, 7)}月
        </strong>
        <button title="下个月" onClick={() => jump(month(cursor + '-01', 1))}>
          <ChevronRight />
        </button>
      </div>
      <div className="miniGrid">
        {week.map((w) => (
          <b key={w}>{w}</b>
        ))}
      </div>
      <div
        ref={scroll}
        className="miniWeeks"
        onScroll={({ currentTarget: el }) => {
          if (!el.clientHeight) return;
          const height = el.clientHeight / visibleWeeks;
          const offset = Math.round(el.scrollTop / height) - visibleWeeks;
          setCursor(shift(first, offset * 7 + 17).slice(0, 7));
          if (Math.abs(offset) >= visibleWeeks / 2) {
            // Commit the matching dates before the compensating scroll emits its own event.
            flushSync(() => setFirst(shift(first, offset * 7)));
            el.scrollTop -= offset * height;
          }
        }}
      >
        {weeks.map((days) => (
          <div className={'miniGrid' + (days[0]!.d === selectedWeek ? ' inWeek' : '')} key={days[0]!.d}>
            {days.map(({ d, marks }) => (
              <button
                title={d}
                tabIndex={d === tabDay ? 0 : -1}
                onKeyDown={(event) => {
                  const step: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -7, ArrowDown: 7 };
                  const delta = step[event.key];
                  if (!delta) return;
                  event.preventDefault();
                  scroll.current?.querySelector<HTMLButtonElement>(`[title="${shift(d, delta)}"]`)?.focus();
                }}
                onClick={() => onPick(d)}
                aria-pressed={d === selected}
                className={d.slice(0, 7) !== cursor ? 'off' : ''}
                key={d}
              >
                <span className={d === currentDay ? 'dateToday' : ''}>{+d.slice(-2)}</span>
                <small>
                  {marks.map((m) => (
                    <i key={m} style={{ background: m }} />
                  ))}
                </small>
              </button>
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}
function DayRail({ p, day }: { p: Screen; day: Day }) {
  return (
    <div className="dayRail">
      <Mini db={p.db} selected={day.s} items={p.items} now={p.now} onPick={p.go} />
      <section>
        <h2>
          {+day.s.slice(5, 7)}月{+day.s.slice(-2)}日星期{week[weekday(day.s)]}
        </h2>
        {day.entries.map((o) => (
          <Entry key={occKey(o)} {...{ o, p, s: day.s }} context="sideEntry" />
        ))}
        {!day.entries.length && (
          <button onClick={() => p.create(day.s, false)}>
            <Plus />
            添加日程
          </button>
        )}
      </section>
    </div>
  );
}
function Grid(p: Screen & { days: Day[] }) {
  const ref = useRef<HTMLDivElement>(null);
  const activeView = useWorkspaceActivity();
  const active = useRef('');
  const [preview, setPreview] = useState<Occ>();
  const [dropDay, setDropDay] = useState('');
  const day = p.view === '日';
  const stop = () => {
    active.current = '';
    setDropDay('');
    setPreview(undefined);
  };
  // A fast pointer may cross several child elements without a dragover event.
  const hoverAll = (e: DragEvent<HTMLDivElement>) => {
    const s = e.currentTarget.dataset.day!;
    if (!active.current.startsWith('move:')) return;
    e.preventDefault();
    setDropDay(s);
    setPreview(undefined);
  };
  const hoverTime = (e: DragEvent<HTMLDivElement>) => {
    const s = e.currentTarget.dataset.day!;
    e.preventDefault();
    setDropDay('');
    const a = proposal(p, active.current, s, rangeAt(e));
    if (
      !a ||
      a.date !== preview?.date ||
      a.slot.from !== preview?.slot.from ||
      a.slot.to !== preview?.slot.to ||
      a.last !== preview?.last
    )
      setPreview(a);
  };
  useEffect(() => {
    if (!activeView) { stop(); return; }
    window.addEventListener('dragend', stop);
    window.addEventListener('drop', stop);
    return () => {
      window.removeEventListener('dragend', stop);
      window.removeEventListener('drop', stop);
    };
  }, [activeView]);
  useEffect(() => {
    if (!activeView) return;
    const pane = ref.current;
    if (!pane) return;
    const first = Math.min(
      480,
      ...p.days.flatMap((d) => d.entries.filter((o) => !o.slot.all).map((o) => start(o, d.s))),
    );
    pane.scrollTop = Math.max(
      0,
      (first * pane.querySelector('.column')!.getBoundingClientRect().height) / 1440 - 16,
    );
    const wrap = pane.closest<HTMLElement>('.gridWrap');
    if (day || !wrap) return;
    const index = p.days.findIndex((d) => d.s === p.anchor);
    // Splitting the workspace can change the visible week without a window resize.
    const observer = new ResizeObserver(() => {
      const column = pane.querySelector('.column');
      if (!column || !wrap.clientWidth) return;
      wrap.scrollLeft =
        wrap.clientWidth <= 800 ? Math.max(0, (index - 1) * column.getBoundingClientRect().width) : 0;
      wrap.style.setProperty('--pan', wrap.scrollLeft + 'px');
    });
    observer.observe(wrap);
    return () => observer.disconnect();
  }, [activeView, p.view, p.anchor]);
  return (
    <div
      className={'gridWrap ' + (day ? 'single' : 'weekly') + (p.railOpen ? ' railOpen' : '')}
      onScroll={(e) => {
        const wrap = e.currentTarget;
        wrap.style.setProperty('--pan', wrap.scrollLeft + 'px');
      }}
      onDragEnd={stop}
    >
      <div className="gridPane" style={{ '--days': p.days.length } as CSSProperties}>
        <div className="gridTop">
          {day ? (
            <div className="dayHeading">
              {p.anchor.slice(5).replace('-', '/')}　星期{week[weekday(p.anchor)]}
            </div>
          ) : (
            <>
              <span className="timezone">
                {
                  Intl.DateTimeFormat('en', { timeZoneName: 'shortOffset' })
                    .formatToParts(new Date(p.now))
                    .find((x) => x.type === 'timeZoneName')?.value
                }
              </span>
              {p.days.map(({ s }) => (
                <button key={s} data-current={s === today()} onClick={() => p.go(s)}>
                  周{week[weekday(s)]}
                  <span className={s === today() ? 'dateToday' : ''}>{+s.slice(-2)}</span>
                </button>
              ))}
            </>
          )}
        </div>
        <div className="gridTop allDay">
          <span>全天</span>
          {p.days.map(({ s, entries }) => (
            <div
              key={s}
              data-current={s === today()}
              className={'allDate' + (dropDay === s ? ' dropHere' : '')}
              data-day={s}
              onDragStartCapture={(e) => {
                active.current =
                  (e.target as HTMLElement).closest<HTMLElement>('[data-token]')?.dataset.token || '';
              }}
              onDragEnter={hoverAll}
              onDragOver={hoverAll}
              onDragLeave={(e) => {
                if (!e.currentTarget.contains(e.relatedTarget as Node | null))
                  setDropDay((prev) => (prev === s ? '' : prev));
              }}
              onDrop={(e) => {
                drop(e, p, s, 'all');
                stop();
              }}
            >
              {entries
                .filter((o) => o.slot.all)
                .map((o) => (
                  <Entry key={occKey(o)} {...{ o, p, s }} context="allEntry" />
                ))}
              <button className="quick" title={'添加全天待办 ' + s} onClick={() => p.create(s, true)}>
                <Plus size={15} />
              </button>
            </div>
          ))}
        </div>
        <div className="hours" ref={ref}>
          <div className="axis">
            {Array.from({ length: 24 }, (_, i) => (
              <span key={i}>{pad(i)}:00</span>
            ))}
          </div>
          {p.days.map(({ s, entries }) => {
            const timed = entries.filter((o) => !o.slot.all);
            const peers = timed.filter((o) => !preview || occKey(o) !== occKey(preview));
            const ghost =
              preview &&
              preview.date <= s &&
              preview.last >= s &&
              (s < preview.last || preview.slot.to !== '00:00')
                ? preview
                : undefined;
            if (ghost) peers.push(ghost);
            peers.sort((a, b) => start(a, s) - start(b, s));
            const lanes = lanesFor(peers, s);
            return (
              <div
                className="column"
                data-current={s === today()}
                key={s}
                data-day={s}
                onDragEnter={hoverTime}
                onDragOver={hoverTime}
                onDrop={(e) => {
                  drop(e, p, s, rangeAt(e));
                  stop();
                }}
              >
                {Array.from({ length: 48 }, (_, i) => (
                  <button
                    key={i}
                    className="slot"
                    aria-label={'新建日程 ' + s + ' ' + time(i * 30)}
                    onClick={() => p.create(s, false, i * 30)}
                  />
                ))}
                {s === today() && (
                  <div
                    className="now"
                    style={{
                      top: (new Date(p.now).getHours() * 60 + new Date(p.now).getMinutes()) / 14.4 + '%',
                    }}
                  />
                )}
                {[...timed, ...(ghost ? [ghost] : [])].map((o) => {
                  const lane = lanes.get(o);
                  const width = 100 / (lane?.total || 1);
                  const move = (e: DragEvent, resize = false) => {
                    drag(e, o, resize);
                    active.current = dragToken(o, resize);
                  };
                  return (
                    <RowMenu target={o} key={(o === ghost ? 'ghost' : 'item') + occKey(o)}>
                      <div
                        title={o.item.title + ' · ' + label(o, s)}
                        data-entry={o.item.id}
                        data-short={end(o, s) - start(o, s) <= 30}
                        className={'timed ' + (o === ghost ? 'ghost' : !lane ? 'source' : '')}
                        style={{
                          ...palette(p.db, o.item),
                          top: start(o, s) / 14.4 + '%',
                          height: (end(o, s) - start(o, s)) / 14.4 + '%',
                          width: width + '%',
                          left: width * (lane?.index || 0) + '%',
                        }}
                      >
                        <button
                          className="solid"
                          aria-label={o.item.title + ' ' + label(o, s)}
                          draggable
                          onDragStart={(e) => move(e)}
                          onClick={() => p.open(o)}
                        >
                          {title(o)}
                          <small>{label(o, s)}</small>
                        </button>
                        {o.date === o.last && (
                          <span
                            className="resize"
                            title="拖动调整时长"
                            draggable
                            onDragStart={(e) => move(e, true)}
                          />
                        )}
                      </div>
                    </RowMenu>
                  );
                })}
              </div>
            );
          })}
        </div>
      </div>
      {day && <DayRail p={p} day={p.days[0]!} />}
    </div>
  );
}
