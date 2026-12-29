import type { TeamMember } from "./team-api";
import type { TeamDraft } from "./team-view";
import { memberLabel } from "./TeamProfile";

export function mentionLabel(member: TeamMember, roster: TeamMember[]) {
  return "@" + rosterLabel(member, roster);
}

export function rosterLabel(member: TeamMember, roster: TeamMember[]) {
  const label = memberLabel(member);
  const peers = roster.filter(m => memberLabel(m) === label);
  const index = peers.findIndex(m => m.id === member.id);
  return peers.length > 1 && index >= 0 ? label + "（" + (index + 1) + "）" : label;
}

export function memberOption(member: TeamMember, roster: TeamMember[], names: boolean) {
  return rosterLabel(member, roster) + (names ? " " + member.name : "");
}

type Marker = { id: string; start: number; end: number };
type Address = Pick<TeamDraft, "mentions" | "text" | "mentionStarts">;

export function markers(draft: Address, roster: TeamMember[]) {
  const result: Marker[] = [];
  const missing: string[] = [];
  for (const [i, id] of draft.mentions.entries()) {
    const member = roster.find(m => m.id === id);
    if (!member) { missing.push(id); continue; }
    const label = mentionLabel(member, roster);
    const position = draft.mentionStarts?.[i];
    let start = position ?? draft.text.indexOf(label);
    if (position == null) {
      while (start >= 0 && result.some(m => m.start === start)) start = draft.text.indexOf(label, start + label.length);
    }
    const end = start + label.length;
    if (start < 0 || draft.text.slice(start, end) !== label || result.some(r => r.start === start)) {
      missing.push(id);
    } else result.push({ id, start, end });
  }
  return { result, missing };
}

function addressOf(text: string, ranges: Marker[], missing: string[] = []): Address {
  const sorted = ranges.sort((a, b) => a.start - b.start);
  return { text, mentions: [...sorted.map(r => r.id), ...missing], mentionStarts: [...sorted.map(r => r.start), ...missing.map(() => text.length)] };
}

export function editMentions(draft: Address, roster: TeamMember[], text: string, cursor: number, member?: TeamMember) {
  const { result, missing } = markers(draft, roster);
  const delta = text.length - draft.text.length;
  let after = text.length;
  while (after > cursor && after > delta && text[after - 1] === draft.text[after - delta - 1]) after--;
  const oldEnd = after - delta;
  let begin = 0;
  while (begin < Math.min(after, oldEnd) && text[begin] === draft.text[begin]) begin++;
  const next: Marker[] = [];
  for (const marker of result) {
    if (marker.end <= begin) next.push(marker);
    else if (marker.start >= oldEnd) next.push({ ...marker, start: marker.start + delta, end: marker.end + delta });
  }
  if (member) {
    const length = mentionLabel(member, roster).length;
    next.push({ id: member.id, start: cursor - 1 - length, end: cursor - 1 });
  }
  return addressOf(text, next, text ? missing : []);
}

export function removeMissing(draft: Address, roster: TeamMember[]) {
  return addressOf(draft.text, markers(draft, roster).result);
}

export function validMentions(draft: Address, roster: TeamMember[]) {
  const { result, missing } = markers(draft, roster);
  if (missing.length || result.some(m => !/^(?:$|[\s，,、。！？:：])/u.test(draft.text.slice(m.end)))) return false;
  const labels = new Set(roster.map(m => mentionLabel(m, roster)));
  for (const label of labels) {
    let start = draft.text.indexOf(label);
    while (start >= 0) {
      if (/^(?:$|[\s，,、。！？:：])/u.test(draft.text.slice(start + label.length)) && !result.some(r => r.start === start)) return false;
      start = draft.text.indexOf(label, start + label.length);
    }
  }
  return true;
}
