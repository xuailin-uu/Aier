export function installControlInput() {
  const standaloneButtons = 'button:not([role], [aria-haspopup], [data-radix-collection-item]), button[role="button"]:not([aria-haspopup], [data-radix-collection-item]), [role="button"][tabindex]:not(button), input:is([type="button"], [type="submit"], [type="reset"])';
  let restoreTabStops: (() => void) | undefined;
  let restoreTabTimer: number | undefined;

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === "Tab" || event.key.startsWith("Arrow") || event.key === "Enter" || event.key === " ") {
      delete document.documentElement.dataset.pointerInput;
    }
    if (event.key !== "Tab" || event.altKey || event.ctrlKey || event.metaKey) return;
    restoreTabStops?.();
    const controls = Array.from(document.querySelectorAll<HTMLElement>(standaloneButtons))
      .filter(control => control.tabIndex >= 0 && !control.matches(":disabled"));
    const previous = controls.map(control => control.getAttribute("tabindex"));
    controls.forEach(control => { control.tabIndex = -1; });
    restoreTabStops = () => {
      window.clearTimeout(restoreTabTimer);
      controls.forEach((control, index) => {
        if (control.getAttribute("tabindex") !== "-1") return;
        const value = previous[index];
        if (value == null) control.removeAttribute("tabindex");
        else control.setAttribute("tabindex", value);
      });
      restoreTabStops = undefined;
    };
    restoreTabTimer = window.setTimeout(restoreTabStops, 0);
  }

  function onPointerDown() {
    document.documentElement.dataset.pointerInput = "";
  }
  document.addEventListener("pointerdown", onPointerDown, true);
  document.addEventListener("keydown", onKeyDown, true);
  return () => {
    document.removeEventListener("pointerdown", onPointerDown, true);
    document.removeEventListener("keydown", onKeyDown, true);
    delete document.documentElement.dataset.pointerInput;
    restoreTabStops?.();
  };
}
