import { useVirtualScrollPosition } from "../../lib/use-virtual-scroll-position";
import type { CloudHandoff } from "../../lib/ipc/bindings";
import { useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import { Check, ChevronDown, ChevronRight, Minus, Pin, MoreHorizontal } from "lucide-react";
import { useDndContext, useDroppable } from "@dnd-kit/core";
import { Checkbox } from "radix-ui";
import { useDraggableItem } from "../../components/ui/DragDrop";
import { CloudDocumentIcon, documentDisplayName } from "./presentation";
import { selectionState, type TreeSelection } from "./tree-selection";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger, ContextMenu, ContextMenuContent, ContextMenuTrigger, SidebarMenu, SidebarMenuButton, SidebarMenuItem } from "../../components/ui";
import type { CloudDocumentMeta, CloudDocumentPage } from "../../lib/ipc/bindings";
import { CLOUD_LIST_ROW_GAP, CLOUD_LIST_ROW_HEIGHT, useCloudListViewport, type useCloudDocumentList } from "./use-cloud-document-list";

type Props = { position: CloudHandoff;
  page: CloudDocumentPage;
  query: ReturnType<typeof useCloudDocumentList>;
  batch: boolean;
  selection: TreeSelection;
  onSelect: (meta: CloudDocumentMeta) => void;
  expanded: ReadonlySet<string>;
  flat: boolean;
  activeId: string | undefined;
  busy: boolean;
  revealId: string | null;
  onToggle: (meta: CloudDocumentMeta) => void;
  onTogglePin: (meta: CloudDocumentMeta) => void;
  onOpen: (meta: CloudDocumentMeta) => void;
  onReveal: (id: string) => void;
  actions: (meta: CloudDocumentMeta, menu: "context" | "dropdown") => ReactNode;
  folderActions: (meta: CloudDocumentMeta) => ReactNode;
};

/** Metadata has a native-catalog bound; offscreen rows have no editor instances. */
export function CloudDocumentTree({ position, page, query, expanded, flat, activeId, busy, revealId, onToggle, onTogglePin, onOpen, onReveal, actions, folderActions, batch, selection, onSelect }: Props) {
  const scroll = useRef<HTMLDivElement>(null);
  const rootDrop = useDroppable({ id: "cloud-root-tree", data: { parentId: null }, disabled: busy });
  const [focused, setFocused] = useState<string | null>(null);
  const rows = page.entries;
  const focusIndex = Math.max(0, rows.findIndex(meta => meta.id === focused));
  const virtual = useVirtualizer({
    count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => CLOUD_LIST_ROW_HEIGHT, gap: CLOUD_LIST_ROW_GAP, overscan: 6,
    getItemKey: index => rows[index]!.id,
    rangeExtractor: range => [...new Set([...defaultRangeExtractor(range), focusIndex])].sort((a, b) => a - b),
  });
  useCloudListViewport(query, scroll, virtual.getVirtualItems().at(-1)?.index, CLOUD_LIST_ROW_HEIGHT + CLOUD_LIST_ROW_GAP);
  const revealed = useRef<string | null>(null);
  useLayoutEffect(() => { revealed.current = null; }, [query.scopeKey]);
  useLayoutEffect(() => {
    if (!revealId) { revealed.current = null; return; }
    if (query.isPlaceholderData || revealed.current === revealId) return;
    const index = rows.findIndex(meta => meta.id === revealId);
    if (index >= 0) { revealed.current = revealId; setFocused(revealId); virtual.scrollToIndex(index); }
  }, [revealId, rows, virtual, query.isPlaceholderData, query.scopeKey]);
  useVirtualScrollPosition(scroll, !query.isPlaceholderData, rows.length, position.treeScroll, offset => { position.treeScroll = offset; });
  const focus = (index: number) => {
    const next = Math.max(0, Math.min(rows.length - 1, index));
    setFocused(rows[next]?.id ?? null); virtual.scrollToIndex(next);
  };
  return <div className="cloud-documents__tree" ref={node => { scroll.current = node; rootDrop.setNodeRef(node); }} data-root-over={rootDrop.isOver} role="tree" aria-label="文档树" tabIndex={0}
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
        case " ": case "Enter": if (event.key === " " && batch) onSelect(meta); else if (meta.kind === "folder" && !flat) onToggle(meta); else onOpen(meta); break;
        case "F10": if (event.shiftKey) { event.preventDefault(); document.getElementById(`cloud-tree-${meta.id}`)?.querySelector(".cloud-documents__row")?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: scroll.current?.getBoundingClientRect().left ?? 0, clientY: scroll.current?.getBoundingClientRect().top ?? 0 })); } break;
      }
    }}>
    <SidebarMenu role="presentation" className="cloud-documents__tree-rows" style={{ height: virtual.getTotalSize() }}>
      {virtual.getVirtualItems().map(item => {
        const meta = rows[item.index]!;
        const depth = flat ? 1 : (page.ancestors[meta.id]?.length ?? 0) + 1;
        return <CloudTreeRow key={meta.id} meta={meta} depth={depth} ancestors={page.ancestors[meta.id] ?? []} path={page.paths[meta.id] ?? meta.name}
          style={{ transform: `translateY(${item.start}px)`, paddingInlineStart: `calc(var(--feature-sidebar-tree-indent) * ${depth - 1})`, minWidth: `calc(var(--feature-sidebar-tree-indent) * ${depth - 1} + 220px)` }}
          focused={focusIndex === item.index} onFocus={() => setFocused(meta.id)} onClick={() => { setFocused(meta.id); scroll.current?.focus(); if (meta.kind === "folder" && !flat) onToggle(meta); else onOpen(meta); }}
          expanded={expanded.has(meta.id)} hasChildren={page.foldersWithChildren.includes(meta.id)} active={activeId === meta.id} flat={flat} busy={busy} batch={batch} selection={selection} onSelect={() => onSelect(meta)} onTogglePin={() => onTogglePin(meta)}
          actions={actions(meta, "context")} moreActions={actions(meta, "dropdown")} folderActions={meta.kind === "folder" ? folderActions(meta) : null} />;
      })}
    </SidebarMenu>
  </div>;
}


type RowProps = {
  meta: CloudDocumentMeta; depth: number; ancestors: string[]; path: string; style: CSSProperties;
  focused: boolean; onFocus: () => void; onClick: () => void; expanded: boolean; hasChildren: boolean; active: boolean; flat: boolean; busy: boolean;
  batch: boolean; selection: TreeSelection; onSelect: () => void; onTogglePin: () => void; actions: ReactNode; moreActions: ReactNode; folderActions: ReactNode;
};
function CloudTreeRow({ meta, depth, ancestors, path, style, focused, onFocus, onClick, expanded, hasChildren, active, flat, busy, batch, selection, onSelect, onTogglePin, actions, moreActions, folderActions }: RowProps) {
  const { active: activeDrag } = useDndContext();
  const drag = useDraggableItem({
    id: meta.id,
    data: { meta },
    disabled: busy || meta.deleted,
    preview: {
      label: documentDisplayName(meta),
      icon: <CloudDocumentIcon expanded={!flat && hasChildren && expanded} kind={meta.kind} name={meta.name} folderColor={meta.folderColor} />,
    },
  });
  const drop = useDroppable({ id: `cloud-folder:${meta.id}`, data: { parentId: meta.id }, disabled: busy || meta.deleted || meta.kind !== "folder" || activeDrag?.id === meta.id || ancestors.includes(String(activeDrag?.id)) });
  const checked = selectionState(meta.id, ancestors, selection);
  return <SidebarMenuItem ref={drop.setNodeRef} role="treeitem" id={`cloud-tree-${meta.id}`} aria-label={meta.name} aria-level={depth}
    aria-expanded={meta.kind === "folder" && !flat && hasChildren ? expanded : undefined} aria-selected={batch ? checked === true : active}
    className="cloud-documents__tree-row" style={style} data-drop-id={`cloud-folder:${meta.id}`} data-over={drop.isOver} data-drag-source={drag.dragSource}>
    {batch && <Checkbox.Root className="cloud-documents__checkbox" aria-label={`选择 ${meta.name}`} checked={checked} disabled={busy} onCheckedChange={onSelect}>
      <Checkbox.Indicator>{checked === "indeterminate" ? <Minus size={12} /> : <Check size={12} />}</Checkbox.Indicator>
    </Checkbox.Root>}
    <ContextMenu><ContextMenuTrigger asChild>
      <SidebarMenuButton ref={drag.setNodeRef} className="cloud-documents__row" {...drag.listeners} aria-label={meta.name}
        aria-current={active && meta.kind !== "folder" ? "page" : undefined}
        data-focused={focused} tabIndex={-1} disabled={busy} title={path} onFocus={onFocus} onClick={onClick}>
        {meta.kind === "folder" && !flat && hasChildren ? (expanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />) : <span className="cloud-documents__tree-indent" aria-hidden="true" />}<CloudDocumentIcon expanded={!flat && hasChildren && expanded} kind={meta.kind} name={meta.name} folderColor={meta.folderColor} />
        <span className="cloud-documents__row-label">{documentDisplayName(meta)}</span>
      </SidebarMenuButton>
    </ContextMenuTrigger><ContextMenuContent className="cloud-documents__scroll-surface">{actions}</ContextMenuContent></ContextMenu>
    {meta.pinned && <button className="cloud-documents__pin-button" aria-label={`取消置顶 ${meta.name}`} title="取消置顶" disabled={busy} onClick={onTogglePin}><Pin size={13} /></button>}
    <div className="cloud-documents__row-actions">{folderActions}
      <DropdownMenu><DropdownMenuTrigger asChild><button className="icon-button" aria-label={`${meta.name} 更多`} title="更多" disabled={busy}><MoreHorizontal size={16} /></button></DropdownMenuTrigger><DropdownMenuContent className="cloud-documents__scroll-surface" align="end">{moreActions}</DropdownMenuContent></DropdownMenu>
    </div>
  </SidebarMenuItem>;
}

export function CloudTreeRoot({ children }: { children: ReactNode }) {
  const drop = useDroppable({ id: "cloud-root", data: { parentId: null } });
  return <div ref={drop.setNodeRef} className="cloud-documents__drop-root" data-over={drop.isOver}>{children}</div>;
}
