import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, ChevronRight, FileText, Folder, Pin } from "lucide-react";
import { ContextMenu, ContextMenuContent, ContextMenuTrigger, SidebarMenu, SidebarMenuButton, SidebarMenuItem } from "../../components/ui";
import type { CloudDocumentMeta, CloudDocumentPage } from "../../lib/ipc/bindings";

type Props = {
  page: CloudDocumentPage;
  expanded: ReadonlySet<string>;
  flat: boolean;
  activeId: string | undefined;
  busy: boolean;
  revealId: string | null;
  onToggle: (meta: CloudDocumentMeta) => void;
  onOpen: (meta: CloudDocumentMeta) => void;
  onReveal: (id: string) => void;
  actions: (meta: CloudDocumentMeta) => ReactNode;
  folderActions: (meta: CloudDocumentMeta) => ReactNode;
};

/** Only the current metadata page is retained; offscreen rows have no editor instances. */
export function CloudDocumentTree({ page, expanded, flat, activeId, busy, revealId, onToggle, onOpen, onReveal, actions, folderActions }: Props) {
  const scroll = useRef<HTMLDivElement>(null);
  const [focused, setFocused] = useState<string | null>(null);
  const rows = page.entries;
  const focusIndex = Math.max(0, rows.findIndex(meta => meta.id === focused));
  const virtual = useVirtualizer({
    count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => 36, overscan: 6,
    getItemKey: index => rows[index]!.id,
    rangeExtractor: range => [...new Set([...defaultRangeExtractor(range), focusIndex])].sort((a, b) => a - b),
  });
  useLayoutEffect(() => {
    const index = rows.findIndex(meta => meta.id === revealId);
    if (index >= 0) { setFocused(revealId); virtual.scrollToIndex(index); }
  }, [revealId, rows, virtual]);
  const focus = (index: number) => {
    const next = Math.max(0, Math.min(rows.length - 1, index));
    setFocused(rows[next]?.id ?? null); virtual.scrollToIndex(next);
  };
  return <div className="cloud-documents__tree" ref={scroll} role="tree" aria-label="文档树" tabIndex={0}
    aria-activedescendant={rows[focusIndex] ? `cloud-tree-${rows[focusIndex].id}` : undefined}
    onKeyDown={event => {
      if (busy || (event.target !== event.currentTarget && !(event.target instanceof HTMLElement && event.target.closest(".cloud-documents__row")))) return;
      const meta = rows[focusIndex];
      if (!meta) return;
      if (["ArrowDown", "ArrowUp", "Home", "End", "ArrowLeft", "ArrowRight", "Enter", " "].includes(event.key)) event.preventDefault();
      switch (event.key) {
        case "ArrowDown": focus(focusIndex + 1); break;
        case "ArrowUp": focus(focusIndex - 1); break;
        case "Home": focus(0); break;
        case "End": focus(rows.length - 1); break;
        case "ArrowRight": if (meta.kind === "folder" && !flat) { if (!expanded.has(meta.id)) onToggle(meta); else focus(focusIndex + 1); } break;
        case "ArrowLeft": if (!flat) { if (expanded.has(meta.id)) onToggle(meta); else if (meta.parentId) onReveal(meta.parentId); } break;
        case "Enter": case " ": if (meta.kind === "folder" && !flat) onToggle(meta); else onOpen(meta); break;
        case "F10": if (event.shiftKey) { event.preventDefault(); document.getElementById(`cloud-tree-${meta.id}`)?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: scroll.current?.getBoundingClientRect().left ?? 0, clientY: scroll.current?.getBoundingClientRect().top ?? 0 })); } break;
      }
    }}>
    <SidebarMenu role="presentation" className="cloud-documents__tree-rows" style={{ height: virtual.getTotalSize() }}>
      {virtual.getVirtualItems().map(item => {
        const meta = rows[item.index]!;
        const depth = flat ? 1 : (page.ancestors[meta.id]?.length ?? 0) + 1;
        return <SidebarMenuItem role="presentation" key={meta.id} className="cloud-documents__tree-row" style={{ transform: `translateY(${item.start}px)`, paddingInlineStart: (depth - 1) * 16, minWidth: (depth - 1) * 16 + 180 }}>
          <ContextMenu>
            <ContextMenuTrigger asChild>
              <SidebarMenuButton id={`cloud-tree-${meta.id}`} className="cloud-documents__row" role="treeitem" aria-label={meta.name}
                aria-level={depth} aria-expanded={meta.kind === "folder" && !flat ? expanded.has(meta.id) : undefined}
                aria-selected={activeId === meta.id} aria-current={activeId === meta.id ? "page" : undefined}
                data-focused={focusIndex === item.index} tabIndex={-1} disabled={busy} title={page.paths[meta.id] ?? meta.name}
                onFocus={() => setFocused(meta.id)} onClick={() => { setFocused(meta.id); scroll.current?.focus(); if (meta.kind === "folder" && !flat) onToggle(meta); else onOpen(meta); }}>
                {meta.kind === "folder" ? <>{expanded.has(meta.id) && !flat ? <ChevronDown size={12} /> : <ChevronRight size={12} />}<Folder size={15} /></> : <FileText size={15} />}
                <span>{meta.name}</span>{meta.pinned && <Pin size={12} aria-label="已置顶" />}
              </SidebarMenuButton>
            </ContextMenuTrigger>
            <ContextMenuContent>{actions(meta)}</ContextMenuContent>
          </ContextMenu>
          {meta.kind === "folder" && folderActions(meta)}
        </SidebarMenuItem>;
      })}
    </SidebarMenu>
  </div>;
}
