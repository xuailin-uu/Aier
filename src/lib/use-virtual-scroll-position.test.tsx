import { StrictMode, act } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { createCommitHost } from "../../test/react-commit-host";
import { useVirtualScrollPosition } from "./use-virtual-scroll-position";

afterEach(() => { vi.unstubAllGlobals(); });

it("reaches a deep row after several pages, obeys user scrolling and removes all hidden listeners", async () => {
  const { root } = createCommitHost();
  let limit = 100;
  let top = 0;
  const target = Object.defineProperty(new EventTarget(), "scrollTop", {
    get: () => top,
    set: (y: number) => { top = Math.min(limit, y); },
  });
  const ref = { current: target as HTMLElement };
  const write = vi.fn();
  function List({ length, active }: { length: number; active: boolean }) {
    useVirtualScrollPosition(ref, active, length, 460, write);
    return null;
  }
  const render = (length: number, active = true) => act(async () => {
    root.render(<StrictMode><List length={length} active={active} /></StrictMode>);
  });
  const scroll = () => target.dispatchEvent(new Event("scroll"));
  await render(0);
  expect(top).toBe(0);
  await render(10);
  expect(top).toBe(100);
  scroll();
  expect(write).not.toHaveBeenCalled();
  limit = 650;
  await render(50);
  expect(top).toBe(460);
  top = 330;
  scroll();
  expect(write).toHaveBeenCalledExactlyOnceWith(330);
  await render(50, false);
  top = 0;
  scroll();
  expect(write).toHaveBeenCalledOnce();
  limit = 150;
  await render(10);
  target.dispatchEvent(new Event("wheel"));
  top = 55;
  scroll();
  limit = 650;
  await render(50);
  expect(write).toHaveBeenLastCalledWith(55);
  expect(top).toBe(55);
  await act(async () => root.unmount());
  scroll();
  expect(write).toHaveBeenCalledTimes(2);
});
