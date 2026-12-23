import { sampleSchedule } from './examples';
import { useSyncExternalStore } from 'react';
import { z } from 'zod';
import { colors, createSchedule, local, ymd, type Data } from './model';

const key = 'developer-toolbox.schedule.v1';
const id = z.string().min(1);
const color = z.string().refine((c) => colors.includes(c) || /^#[0-9a-f]{6}$/i.test(c));
const named = z.object({ id, name: id, color });
const date = z.string().refine((s) => !s || (/^\d{4}-\d{2}-\d{2}$/.test(s) && ymd(local(s)) === s));
const time = z.string().regex(/^([01]\d|2[0-3]):[0-5]\d$/);
const slot = z.object({
  start: date,
  end: date,
  from: time,
  to: time,
  all: z.boolean(),
  task: z.boolean(),
  savedMinutes: z.number().finite().optional(),
  fromEvent: z.boolean().optional(),
});
const repeat = z.object({
  freq: z.enum(['', 'hour', 'day', 'work', 'week', 'month', 'year']),
  day: z.number().int().min(1).max(31).optional(),
  month: z.number().int().min(1).max(12).optional(),
  step: z.number().int().positive(),
  days: z.array(z.number().int().min(0).max(6)),
  end: z.enum(['never', 'date', 'count']),
  until: date,
  count: z.number().finite(),
});
const hourlyKey = z.string().refine((key) =>
  key.length === 16 && key[10] === 'T' && date.safeParse(key.slice(0, 10)).success && time.safeParse(key.slice(11)).success,
);
const occurrence = z.union([z.literal('once'), date.pipe(id), hourlyKey]);
const item = slot
  .extend({
    id,
    title: id,
    group: id,
    body: z.string(),
    priority: z.number().int().min(0).max(3),
    parent: z.string(),
    pin: z.boolean(),
    repeat,
    color: z.union([color, z.literal('')]),
    done: z.array(occurrence),
    skip: z.array(occurrence),
    doing: z.array(occurrence),
    overrides: z.record(occurrence, slot).optional(),
    lanes: z.record(occurrence, id).optional(),
  })
  .refine(
    (a) =>
      (!a.repeat.freq ||
        (a.start &&
          (a.repeat.freq !== 'hour' || !a.all) &&
          (a.repeat.freq !== 'year' || (a.repeat.day ?? Number(a.start.slice(-2))) <=
            new Date(2000, a.repeat.month ?? Number(a.start.slice(5, 7)), 0).getDate()) &&
          (a.repeat.freq !== 'week' || (a.repeat.days.length && new Set(a.repeat.days).size === a.repeat.days.length)) &&
          (a.repeat.end !== 'date' || a.repeat.until >= a.start) &&
          (a.repeat.end !== 'count' || (Number.isInteger(a.repeat.count) && a.repeat.count > 0)))) &&
      [...a.done, ...a.skip, ...a.doing, ...Object.keys(a.overrides ?? {}), ...Object.keys(a.lanes ?? {})]
        .every((key) => key.includes('T') === (a.repeat.freq === 'hour')) &&
      (!a.start || a.end >= a.start),
  );
const schema = z
  .object({
    version: z.literal(1),
    data: z.object({
      board: z.object({ mode: z.enum(['status', 'priority']), columns: z.array(named).min(1) }).optional(),
      groups: z.array(named.extend({ pin: z.boolean() })).min(1),
      items: z.array(item),
      trash: z.array(z.object({ id, items: z.array(item).min(1), at: z.string() })),
    }),
  })
  .refine(({ data }) => {
    const groups = new Set(data.groups.map((g) => g.id));
    const all = [...data.items, ...data.trash.flatMap((batch) => batch.items)];
    const byId = new Map(all.map((a) => [a.id, a]));
    if (groups.size !== data.groups.length || byId.size !== all.length) return false;
    return all.every((a) => {
      if (!groups.has(a.group)) return false;
      const visited = new Set([a.id]);
      let parent = a.parent;
      while (parent) {
        if (visited.has(parent)) return false;
        visited.add(parent);
        parent = byId.get(parent)?.parent ?? '';
      }
      return true;
    });
  });

export function parseSchedule(raw: string): Data {
  return schema.parse(JSON.parse(raw)).data;
}

export function readSchedule(source: Source = 'personal') {
  try {
    const raw = localStorage.getItem(source === 'personal' ? key : previewKey);
    return {
      data: raw === null ? (source === 'personal' ? createSchedule() : sampleSchedule()) : parseSchedule(raw),
      writable: true,
    };
  } catch {
    // Never replace an unreadable or newer snapshot with an empty calendar.
    return { data: createSchedule(), writable: false };
  }
}

export function storeSchedule(data: Data, source: Source = 'personal') {
  const snapshot = { version: 1, data };
  schema.parse(snapshot);
  localStorage.setItem(source === 'personal' ? key : previewKey, JSON.stringify(snapshot));
}

// Keep the preview and personal snapshots separate even after switching tabs or restarting.
const previewKey = key + '.examples';
const sourceKey = key + '.source';
export type Source = 'personal' | 'examples';
export function currentSource(): Source {
  try {
    const saved = localStorage.getItem(sourceKey);
    if (saved === 'personal' || saved === 'examples') return saved;
    return localStorage.getItem(key) === null && localStorage.getItem(previewKey) !== null
      ? 'examples'
      : 'personal';
  } catch {
    return 'personal';
  }
}
const sourceChanged = 'schedule-source-changed';
export function selectSource(source: Source) {
  localStorage.setItem(sourceKey, source);
  globalThis.window?.dispatchEvent(new Event(sourceChanged));
}

function subscribeSource(onChange: () => void) {
  window.addEventListener(sourceChanged, onChange);
  window.addEventListener('storage', onChange);
  return () => {
    window.removeEventListener(sourceChanged, onChange);
    window.removeEventListener('storage', onChange);
  };
}

export function useScheduleSource() {
  return useSyncExternalStore(subscribeSource, currentSource);
}
