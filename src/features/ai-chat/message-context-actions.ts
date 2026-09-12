export const maxReplySelectionBytes = 64 * 1024;

export function replyLinkUrl(value: string): string | null {
  if (value.length > 4096 || /[\u0000-\u001f\u007f]/u.test(value)) return null;
  try {
    const url = new URL(value);
    if (!["http:", "https:"].includes(url.protocol) || !url.hostname || url.username || url.password) return null;
    return url.href;
  } catch {
    return null;
  }
}

export function appendReplySelection(draft: string, selection: string): string {
  const next = draft ? `${draft}\n\n${selection}` : selection;
  if (new TextEncoder().encode(next).length > maxReplySelectionBytes) {
    throw new Error("加入选中文字后超过输入长度上限，请缩小选区或整理草稿。");
  }
  return next;
}

export function selectedReplyText(
  root: HTMLElement,
  selection: Selection | null,
  x: number,
  y: number,
): string {
  if (!selection || selection.isCollapsed || !selection.rangeCount
    || !root.contains(selection.anchorNode) || !root.contains(selection.focusNode)) return "";
  const range = selection.getRangeAt(0);
  // A selection elsewhere must not replace the menu of the link being clicked.
  if ((x !== 0 || y !== 0) && !Array.from(range.getClientRects()).some(
    (rect) => x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom,
  )) return "";
  return selection.toString().trim();
}
