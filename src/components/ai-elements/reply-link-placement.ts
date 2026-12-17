type Bounds = Pick<DOMRectReadOnly, "top" | "right" | "bottom" | "left">;

const previewInset = 8;
export const previewGap = 6;

// Choose for the fully loaded card so a late cover never moves the Open button
// from one side of the link to the other while the pointer approaches it.
export function previewSide(link: Bounds, area: Bounds, width: number, height: number): keyof Bounds {
  const clearance = previewInset + previewGap;
  const below = area.bottom - link.bottom - clearance;
  const above = link.top - area.top - clearance;
  if (below >= height) return "bottom";
  if (above >= height) return "top";
  const right = area.right - link.right - clearance;
  const left = link.left - area.left - clearance;
  if (Math.max(left, right) >= width) return right >= left ? "right" : "left";
  return below >= above ? "bottom" : "top";
}

export function measurePreview(link: HTMLElement, boundary: Element | null) {
  const root = document.documentElement;
  const rect = boundary?.getBoundingClientRect();
  const area = {
    top: Math.max(0, rect?.top ?? 0),
    bottom: Math.min(root.clientHeight, rect?.bottom ?? root.clientHeight),
    left: Math.max(0, rect?.left ?? 0),
    right: Math.min(root.clientWidth, rect?.right ?? root.clientWidth),
  };
  const styles = getComputedStyle(root);
  const rem = parseFloat(styles.fontSize);
  const remToken = (name: string) => parseFloat(styles.getPropertyValue(name)) * rem;
  const anchor = link.getBoundingClientRect();
  const side = previewSide(anchor, area, remToken("--link-preview-width"), remToken("--link-preview-max-height"));
  const availableHeight = side === "bottom" ? area.bottom - anchor.bottom - previewInset - previewGap
    : side === "top" ? anchor.top - area.top - previewInset - previewGap
    : area.bottom - area.top - 2 * previewInset;
  // Radix observes the link and portal, but not a resized message viewport.
  // Express its edges as viewport insets so a composer resize also updates Popper.
  return {
    side,
    compact: availableHeight < remToken("--link-preview-compact-height"),
    padding: {
      top: area.top + previewInset,
      bottom: root.clientHeight - area.bottom + previewInset,
      left: area.left + previewInset,
      right: root.clientWidth - area.right + previewInset,
    },
  };
}
