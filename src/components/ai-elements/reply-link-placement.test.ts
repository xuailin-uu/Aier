import { expect, it } from "vitest";
import { previewSide } from "./reply-link-placement";

const messages = { left: 140, right: 960, top: 80, bottom: 620 };

it.each([
  [160, 90, "bottom"],
  [875, 570, "top"],
  [165, 310, "right"],
  [870, 310, "left"],
  [550, 250, "bottom"],
  [550, 370, "top"],
] as const)("根据消息区四边选择方向 (%i, %i) → %s", (left, top, side) => {
  expect(previewSide({ left, top, right: left + 65, bottom: top + 24 }, messages, 448, 400)).toBe(side);
});

it("输入框展开后切换到更宽裕的上方，保留窄分屏的完整宽度", () => {
  const link = { left: 190, right: 330, top: 300, bottom: 328 };
  const pane = { ...messages, right: 450 };
  expect(previewSide(link, pane, 448, 400)).toBe("bottom");
  expect(previewSide(link, { ...pane, bottom: 450 }, 448, 400)).toBe("top");
});
