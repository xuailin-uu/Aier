import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { lintSingleSelect, lintFilterColors } from "./lint-single-select.mjs";

describe("单选下拉强制检查", () => {
  for (const file of ["Select", "DropdownMenu"]) {
    const path = "src/components/ui/" + file + ".tsx";
    const source = readFileSync(path, "utf8");
    it(file + " 仅允许右侧对勾", () => {
      expect(lintSingleSelect(path, source)).toEqual([]);
      for (const [before, after] of [
        ["right-2", "left-2"], ["pr-8 pl-2", "pr-2 pl-8"], ["<Check ", "<Circle "],
        ['<Check className="size-4" />', '{dot ? <Circle/> : <Check className="size-4" />}'],
      ]) {
        expect(lintSingleSelect(path, source.replaceAll(before, after))).not.toEqual([]);
      }
    });
  }
  it.each([
    '<DropdownMenuRadioItem indicator="dot"/>',
    'import {DropdownMenuRadioItem as Choice} from "./ui"; const x=<Choice indicator={kind}/>;',
    'import {DropdownMenu as Menu} from "radix-ui"; const x=<Menu.RadioItem/>;',
    'import * as R from "radix-ui"; const x=<R.Select.Item/>;',
    '<select/>', '<div role={"menuitemradio"}/>', '<SelectItem className="flex-row-reverse"/>',
  ])("禁止业务层绕开统一单选样式 %s", source => {
    expect(lintSingleSelect("sample.tsx", source).length).toBeGreaterThan(0);
  });
  it("不限制复选菜单、普通按钮、水平单选组及其他 Radix 控件", () => {
    expect(lintSingleSelect("sample.tsx", 'import * as R from "radix-ui"; const x=<><R.Dialog.Root/><DropdownMenuCheckboxItem/><button/><RadioGroup.Item/></>')).toEqual([]);
  });
});

it("拦截筛选按钮的主色覆盖及令牌变蓝", () => {
  const css = readFileSync("src/features/ai-chat/team/team-room.css", "utf8");
  const tokens = readFileSync("src/styles/tokens.css", "utf8");
  expect(lintFilterColors(css, tokens)).toEqual([]);
  expect(lintFilterColors(css.replace("--team-filter-active-foreground", "--primary"), tokens)).not.toEqual([]);
  expect(lintFilterColors(css, tokens.replace("--team-filter-active-foreground: var(--foreground)",
    "--team-filter-active-foreground: var(--primary)"))).not.toEqual([]);
});
