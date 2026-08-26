type ObserveElementNearViewportOptions = {
  preloadMargin?: number;
  viewportSelector?: string;
};

const defaultViewportSelector = ".ai-element-conversation__viewport";

export function observeElementNearViewport(
  element: HTMLElement,
  onVisible: () => void,
  {
    preloadMargin = 160,
    viewportSelector = defaultViewportSelector,
  }: ObserveElementNearViewportOptions = {},
): () => void {
  const viewport = element.closest<HTMLElement>(viewportSelector);
  const scrollTarget: EventTarget = viewport ?? window;
  let observer: IntersectionObserver | null = null;
  let checkFrame: number | null = null;
  let stopped = false;

  const stop = () => {
    if (stopped) return;
    stopped = true;
    observer?.disconnect();
    scrollTarget.removeEventListener("scroll", revealIfWithinPreloadRange);
    if (checkFrame !== null) {
      window.cancelAnimationFrame(checkFrame);
      checkFrame = null;
    }
  };
  const reveal = () => {
    if (stopped) return;
    observer?.disconnect();
    scrollTarget.removeEventListener("scroll", revealIfWithinPreloadRange);
    if (checkFrame !== null) {
      window.cancelAnimationFrame(checkFrame);
      checkFrame = null;
    }
    stopped = true;
    onVisible();
  };
  function revealIfWithinPreloadRange(): boolean {
    if (stopped) return false;
    const elementBounds = element.getBoundingClientRect();
    const viewportBounds = viewport?.getBoundingClientRect() ?? {
      bottom: window.innerHeight,
      left: 0,
      right: window.innerWidth,
      top: 0,
    };
    const withinPreloadRange =
      elementBounds.bottom >= viewportBounds.top - preloadMargin &&
      elementBounds.top <= viewportBounds.bottom + preloadMargin &&
      elementBounds.right >= viewportBounds.left - preloadMargin &&
      elementBounds.left <= viewportBounds.right + preloadMargin;
    if (withinPreloadRange) reveal();
    return withinPreloadRange;
  }

  if (typeof IntersectionObserver === "undefined") {
    reveal();
    return stop;
  }
  if (revealIfWithinPreloadRange()) return stop;

  observer = new IntersectionObserver(
    ([entry]) => {
      if (entry?.isIntersecting) reveal();
    },
    { root: viewport, rootMargin: `${preloadMargin}px` },
  );
  observer.observe(element);
  scrollTarget.addEventListener("scroll", revealIfWithinPreloadRange, {
    once: true,
    passive: true,
  });
  checkFrame = window.requestAnimationFrame(() => {
    checkFrame = window.requestAnimationFrame(() => {
      checkFrame = null;
      revealIfWithinPreloadRange();
    });
  });

  return stop;
}
