import { useEffect, useState } from "react";

export function useActiveAnchor(
  itemIds: readonly string[],
  scrollRoot: HTMLElement | null,
  topOffset = 96,
): string | null {
  const [activeId, setActiveId] = useState<string | null>(null);

  useEffect(() => {
    if (itemIds.length === 0) {
      setActiveId(null);
      return;
    }

    let frame = 0;
    const update = () => {
      frame = 0;
      const rootBounds = scrollRoot?.getBoundingClientRect();
      const rootTop = rootBounds?.top ?? 0;
      const rootBottom = rootBounds?.bottom ?? window.innerHeight;
      let nextId: string | null = null;

      for (const id of itemIds) {
        const element = document.getElementById(id);
        if (!element) continue;
        const bounds = element.getBoundingClientRect();
        if (bounds.top <= rootTop + topOffset) {
          nextId = id;
          continue;
        }
        if (nextId === null && bounds.top < rootBottom) nextId = id;
        break;
      }

      nextId ??= itemIds[0] ?? null;
      setActiveId((current) => (current === nextId ? current : nextId));
    };
    const scheduleUpdate = () => {
      if (frame !== 0) return;
      frame = window.requestAnimationFrame(update);
    };
    const scrollTarget: HTMLElement | Window = scrollRoot ?? window;
    scrollTarget.addEventListener("scroll", scheduleUpdate, { passive: true });
    window.addEventListener("resize", scheduleUpdate);
    scheduleUpdate();

    return () => {
      if (frame !== 0) window.cancelAnimationFrame(frame);
      scrollTarget.removeEventListener("scroll", scheduleUpdate);
      window.removeEventListener("resize", scheduleUpdate);
    };
  }, [itemIds, scrollRoot, topOffset]);

  return activeId;
}
