import { useLayoutEffect, useRef, type RefObject } from "react";

// A virtual scroller may not have enough rows on its first page. Advance
// as pages arrive. Intermediate clamped scroll events must not erase the
// target, but the first user scroll always takes priority.
export function useVirtualScrollPosition(
  ref: RefObject<HTMLElement | null>, active: boolean, length: number,
  target: number | null, update: (value: number) => void,
) {
  const restoring = useRef(false);
  const write = useRef(update);
  useLayoutEffect(() => { write.current = update; });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!active || !el) return;
    restoring.current = true;
    const stop = () => { restoring.current = false; };
    const scroll = () => {
      if (!restoring.current) write.current(Math.max(0, el.scrollTop));
    };
    el.addEventListener("scroll", scroll);
    el.addEventListener("wheel", stop);
    el.addEventListener("pointerdown", stop);
    el.addEventListener("keydown", stop);
    return () => {
      el.removeEventListener("scroll", scroll);
      el.removeEventListener("wheel", stop);
      el.removeEventListener("pointerdown", stop);
      el.removeEventListener("keydown", stop);
    };
  }, [active, ref]);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!active || !el || !restoring.current || length === 0) return;
    el.scrollTop = target ?? 0;
    if (Math.abs(el.scrollTop - (target ?? 0)) < 1) restoring.current = false;
  }, [active, ref, length, target]);
}
