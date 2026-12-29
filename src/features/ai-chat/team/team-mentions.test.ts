import { describe, expect, test } from "vitest";
import type { TeamMember } from "./team-api";
import { editMentions, markers, memberOption, mentionLabel, validMentions } from "./team-mentions";

const people: TeamMember[] = ["first", "second"].map(id => ({
  id, name: "苏晚", position: "设计师", avatar: "", modelId: "", category: "", role: "仅编辑可见",
  style: "自然均衡", customStyle: "", skillIds: null, mcpPluginIds: null,
}));
const first = people[0]!;
const second = people[1]!;
const tag = mentionLabel(first, people) + " ";
const otherTag = mentionLabel(second, people) + " ";
const draft = { text: tag + otherTag + "请检查", mentions: ["first", "second"], mentionStarts: [0, tag.length] };

describe("draft mention ownership", () => {
  test("deletes either of two same-role tokens by the actual caret position", () => {
    expect(editMentions(draft, people, otherTag + "请检查", 0).mentions).toEqual(["second"]);
    expect(editMentions(draft, people, tag + "请检查", tag.length).mentions).toEqual(["first"]);
    expect(memberOption(first, people, true)).not.toEqual(memberOption(second, people, true));
    expect(validMentions(draft, people)).toBe(true);
    expect(tag).toBe("@设计师（1） ");
    expect(otherTag).toBe("@设计师（2） ");
    expect(memberOption(first, people, false)).not.toContain("苏晚");
  });
  test("selection and paste shift subsequent markers in UTF-16 offsets", () => {
    const old = {text: otherTag + "请检查", mentions: ["second"], mentionStarts: [0]};
    const shifted = editMentions(old, people, "🌊 " + old.text, 3);
    expect(shifted.mentionStarts).toEqual([3]);
    const next = editMentions(shifted, people, tag + old.text, tag.length, first);
    expect(next).toEqual(draft);
    expect(validMentions(next, people)).toBe(true);
    expect(editMentions(next, people, "", 0).mentions).toEqual([]);
  });
  test("guards lost members, stale drafts, and unbound duplicate text", () => {
    expect(validMentions(draft, [second])).toBe(false);
    expect(validMentions({ ...draft, text: tag + "请检查" }, people)).toBe(false);
    expect(validMentions({ ...draft, mentions: ["first"] }, people)).toBe(false);
    expect(validMentions({ ...draft, text: tag.trim() + "师" + otherTag }, people)).toBe(false);
    expect(markers({text:draft.text, mentions:draft.mentions},people).result.map(m=>m.id)).toEqual(draft.mentions);
  });
});
