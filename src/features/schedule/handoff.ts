import type { PlannerEditHandoff, PlannerHandoff } from '../../lib/ipc/bindings';
import { instance, make, type Data, type Item, type Occ } from './model';
import type { Source } from './storage';

// Zod normalizes property order when loading persisted items. Fingerprint
// the same semantic fields before and after this normalization.
function stableItem(item: Item) {
  return JSON.stringify(item, (_key, value: unknown) =>
    value && typeof value === 'object' && !Array.isArray(value)
      ? Object.fromEntries(Object.entries(value).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0))
      : value,
  );
}

export async function plannerVersion(item: Item) {
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(stableItem(item)));
  return Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, '0')).join('');
}

export function plannerDraft(
  occurrence: Occ, value: Item, child: string, children: Item[], baseVersion: string,
): PlannerEditHandoff | null {
  const original = occurrence.item;
  // An open rich editor, a new event or changed recurrence settings retain
  // their original consumer. Never partially copy the fields of a full form.
  if (value !== original && stableItem({ ...value, title: original.title, body: original.body }) !== stableItem(original)) {
    return null;
  }
  const draft = {
    unsaved: value.title !== original.title || value.body !== original.body || !!child || children.length > 0,
    sourceId: original.id, occurrence: occurrence.key, baseVersion,
    title: value.title, body: value.body, child, children: children.map(({ id, title }) => ({ id, title })),
  };
  return draft;
}

export function restorePlannerEditor(position: PlannerHandoff | null, source: Source, data: Data, now: number) {
  const draft = position?.edit;
  if (!draft || position?.source !== source) return null;
  const original = data.items.find(item => item.id === draft.sourceId);
  // A deleted event may still have an unsaved title, description and
  // children. Offer explicit creation as a separate item, never resurrect it.
  const item = original ?? make(data.groups[0]!.id, '');
  const date = !original || draft.occurrence === 'once' ? item.start : draft.occurrence;
  return { kind: 'edit' as const, o: instance(item, date, now), draft };
}

export function recoverChildren(group: string, draft: PlannerEditHandoff | null) {
  return draft?.children.map(({ id, title }) => ({ ...make(group, ''), id, title })) ?? [];
}
