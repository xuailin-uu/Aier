import { expect, it } from "vitest";
import { codeLineTone } from "./code-line";

it.each([
  ["const x = 0; // [!code highlight]", "highlight"],
  ["# [!code ++]", "added"],
  ["<!-- [!code --] -->", "removed"],
  ["a /* [!code highlight] */", "highlight"],
  ["const x = '[!code ++]';", undefined],
  ["-1", undefined],
  ["++index", undefined],
] as const)("classifies trailing annotations without editing %s", (line, expected) => {
  expect(codeLineTone(line, false)).toBe(expected);
});

it("distinguishes unified diff lines from patch headers and context", () => {
  const lines = ["--- a/foo", "+++ b/foo", "@@ -1 +1 @@", "-before", "+after", " same", "+", "-"];
  expect(lines.map(line => codeLineTone(line, true))).toEqual([
    undefined, undefined, undefined, "removed", "added", undefined, "added", "removed",
  ]);
});
