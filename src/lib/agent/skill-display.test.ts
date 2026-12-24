import { expect, it } from "vitest";
import { skillDisplayName, skillInvocationLabel, skillSourceLabel, stripUserSkillPrefix } from "./skill-display";

it("shows the same name for matching skills and distinguishes their source", () => {
  expect(skillDisplayName("user/sharpen")).toBe("sharpen");
  expect(skillInvocationLabel("$user/sharpen")).toBe("sharpen");
  expect(skillInvocationLabel("/skill:user/sharpen")).toBe("sharpen");
  expect(skillSourceLabel("user/sharpen")).toBe("用户级");
  expect(skillSourceLabel("project/sharpen")).toBe("项目级");
});

it("removes the namespace from every literal in displayed descriptions and code", () => {
  expect(stripUserSkillPrefix("调用 $user/sharpen\n`$user/review`"))
    .toBe("调用 sharpen\n`review`");
  expect(stripUserSkillPrefix("$project/sharpen 与 user/notes")).toBe("$project/sharpen 与 user/notes");
});
