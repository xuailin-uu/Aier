import { useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import { Check, ChevronDown, ChevronRight, FileText, Folder, PencilRuler, Sheet, GripVertical, Minus, Pin } from "lucide-react";
import { useDraggable, useDroppable } from "@dnd-kit/core";
import { Checkbox } from "radix-ui";
import { selectionState, type TreeSelection } from "./tree-selection";
import { ContextMenu, ContextMenuContent, ContextMenuTrigger, SidebarMenu, SidebarMenuButton, SidebarMenuItem } from "../../components/ui";
import type { CloudDocumentMeta, CloudDocumentPage } from "../../lib/ipc/bindings";

type Props = {
  page: CloudDocumentPage;
  batch: boolean;
  selection: TreeSelection;
  onSelect: (meta: CloudDocumentMeta) => void;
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
export function CloudDocumentTree({ page, expanded, flat, activeId, busy, revealId, onToggle, onOpen, onReveal, actions, folderActions, batch, selection, onSelect }: Props) {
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
        case " ": case "Enter": if (event.key === " " && batch) onSelect(meta); else if (meta.kind === "folder" && !flat) onToggle(meta); else onOpen(meta); break;
        case "F10": if (event.shiftKey) { event.preventDefault(); document.getElementById(`cloud-tree-${meta.id}`)?.querySelector(".cloud-documents__row")?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: scroll.current?.getBoundingClientRect().left ?? 0, clientY: scroll.current?.getBoundingClientRect().top ?? 0 })); } break;
      }
    }}>
    <SidebarMenu role="presentation" className="cloud-documents__tree-rows" style={{ height: virtual.getTotalSize() }}>
      {virtual.getVirtualItems().map(item => {
        const meta = rows[item.index]!;
        const depth = flat ? 1 : (page.ancestors[meta.id]?.length ?? 0) + 1;
        return <CloudTreeRow key={meta.id} meta={meta} depth={depth} ancestors={page.ancestors[meta.id] ?? []} path={page.paths[meta.id] ?? meta.name}
          style={{ transform: `translateY(${item.start}px)`, paddingInlineStart: (depth - 1) * 16, minWidth: (depth - 1) * 16 + 220 }}
          focused={focusIndex === item.index} onFocus={() => setFocused(meta.id)} onClick={() => { setFocused(meta.id); scroll.current?.focus(); if (meta.kind === "folder" && !flat) onToggle(meta); else onOpen(meta); }}
          expanded={expanded.has(meta.id)} active={activeId === meta.id} flat={flat} busy={busy} batch={batch} selection={selection} onSelect={() => onSelect(meta)}
          actions={actions(meta)} folderActions={meta.kind === "folder" ? folderActions(meta) : null} />;
      })}
    </SidebarMenu>
  </div>;
}


type RowProps = {
  meta: CloudDocumentMeta; depth: number; ancestors: string[]; path: string; style: CSSProperties;
  focused: boolean; onFocus: () => void; onClick: () => void; expanded: boolean; active: boolean; flat: boolean; busy: boolean;
  batch: boolean; selection: TreeSelection; onSelect: () => void; actions: ReactNode; folderActions: ReactNode;
};
function CloudTreeRow({ meta, depth, ancestors, path, style, focused, onFocus, onClick, expanded, active, flat, busy, batch, selection, onSelect, actions, folderActions }: RowProps) {
  const drag = useDraggable({ id: meta.id, data: { meta }, disabled: busy || meta.deleted });
  const drop = useDroppable({ id: `cloud-folder:${meta.id}`, data: { parentId: meta.id }, disabled: busy || meta.deleted || meta.kind !== "folder" });
  const checked = selectionState(meta.id, ancestors, selection);
  return <SidebarMenuItem ref={drop.setNodeRef} role="treeitem" id={`cloud-tree-${meta.id}`} aria-label={meta.name} aria-level={depth}
    aria-expanded={meta.kind === "folder" && !flat ? expanded : undefined} aria-selected={batch ? checked === true : active}
    className="cloud-documents__tree-row" style={style} data-over={drop.isOver} data-dragging={drag.isDragging}>
    {batch && <Checkbox.Root className="cloud-documents__checkbox" aria-label={`选择 ${meta.name}`} checked={checked} disabled={busy} onCheckedChange={onSelect}>
      <Checkbox.Indicator>{checked === "indeterminate" ? <Minus size={12} /> : <Check size={12} />}</Checkbox.Indicator>
    </Checkbox.Root>}
    <ContextMenu><ContextMenuTrigger asChild>
      <SidebarMenuButton ref={drag.setNodeRef} className="cloud-documents__row" aria-label={meta.name}
        aria-current={active ? "page" : undefined}
        data-focused={focused} tabIndex={-1} disabled={busy} title={path} onFocus={onFocus} onClick={onClick}>
        {meta.kind === "folder" ? <>{expanded && !flat ? <ChevronDown size={12} /> : <ChevronRight size={12} />}<Folder size={15} /></> : meta.kind === "board" ? <PencilRuler size={15} /> : meta.kind === "sheet" ? <Sheet size={15} /> : <FileText size={15} />}
        <span>{meta.name}</span>{meta.pinned && <Pin size={12} aria-label="已置顶" />}
      </SidebarMenuButton>
    </ContextMenuTrigger><ContextMenuContent>{actions}</ContextMenuContent></ContextMenu>
    {!meta.deleted && <button ref={drag.setActivatorNodeRef} className="icon-button cloud-documents__drag" {...drag.attributes} {...drag.listeners} disabled={busy} aria-label={`拖动 ${meta.name}`} title="拖入文件夹；也可通过右键菜单移动"><GripVertical size={13} /></button>}
    {folderActions}
  </SidebarMenuItem>;
}

export function CloudTreeRoot({ children }: { children: ReactNode }) {
  const drop = useDroppable({ id: "cloud-root", data: { parentId: null } });
  return <strong ref={drop.setNodeRef} className="cloud-documents__drop-root" data-over={drop.isOver}>{children}</strong>;
}
