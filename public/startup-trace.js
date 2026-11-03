// Runs before the module graph. Fixed counters only: never retain URLs, payloads
// or a growing ResourceTiming/long-task history in the resident WebView.
(() => {
  const state = { headMs: performance.now(), longTaskMs: 0, resources: 0, transferBytes: 0 };
  const observers = [];
  for (const type of ["longtask", "resource"]) {
    try {
      const observer = new PerformanceObserver(list => {
        for (const entry of list.getEntries()) {
          if (type === "longtask") state.longTaskMs += entry.duration;
          else { state.resources++; state.transferBytes += entry.transferSize || 0; }
        }
      });
      observer.observe({ type, buffered: true });
      observers.push(observer);
    } catch { /* Older WebView2 builds may not expose long tasks. */ }
  }
  performance.setResourceTimingBufferSize(256);
  const clear = () => performance.clearResourceTimings();
  performance.addEventListener("resourcetimingbufferfull", clear);
  window.__toolboxStartupTrace = state;
  window.addEventListener("pagehide", () => {
    for (const observer of observers) observer.disconnect();
    performance.removeEventListener("resourcetimingbufferfull", clear);
  }, { once: true });
})();
