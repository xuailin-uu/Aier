import { describe, expect, it } from "vitest";
import { detectThreadReferences, threadReferenceLink } from "./thread-references";

describe("detectThreadReferences", () => {
  const id = "01a2a694-576e-7ff0-a5c3-1705edf412d5";
  const link = `Aier://threads/${id}`;

  it("round-trips the sidebar clipboard value in another conversation", () => {
    const copied = threadReferenceLink(id);
    expect(copied).toBe(link);
    expect(detectThreadReferences("请继续处理 " + copied)).toEqual([id]);
    expect(detectThreadReferences(id)).toEqual([]);
  });

  it("finds pasted links in prose and deduplicates case variants", () => {
    expect(detectThreadReferences(`参考（${link}），[原对话](aier://threads/${id.toUpperCase()})`)).toEqual([id]);
  });

  it("ignores partial UUIDs and links embedded in longer tokens", () => {
    expect(detectThreadReferences(`Aier://threads/01a2 ${link}0 x${link} ${link}/path`)).toEqual([]);
  });
});
