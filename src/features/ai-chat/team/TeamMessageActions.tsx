import { ChevronDown, ChevronUp, Copy, CornerDownLeft, Download, LocateFixed, Quote, ScanEye } from "lucide-react";
import { Collapsible } from "radix-ui";
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { toast } from "sonner";

import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "../../../components/ui";
import { errorMessage } from "../../local-terminal/ipc";
import { copyTeamFile, downloadTeamFile } from "./team-files";
import type { TeamFile, TeamMessage, TeamRoom } from "./team-api";

type Area = Pick<DOMRect, "left" | "right" | "top" | "bottom">;
type Placement = { side: "top" | "bottom" | "right" | "left"; offset: number; inset?: number };

export function menuPlacement(box: Area, row: Area, viewport: Area, attachment: boolean): Placement {
  const height = attachment ? 235 : 94;
  const useRow = viewport.bottom - row.bottom >= height || row.top - viewport.top >= height;
  const above = (useRow ? row : box).top - viewport.top;
  const below = viewport.bottom - (useRow ? row : box).bottom;
  if (Math.max(above, below) < height) {
    if (viewport.right - box.right >= 174) return { side: "right", offset: 7 };
    if (box.left - viewport.left >= 174) return { side: "left", offset: 7 };
    if (Math.max(above, below) < 66) return { side: "bottom", offset: 7, inset: Math.max(0, viewport.top - box.top + 12) };
  }
  const top = below < height && above > below;
  return { side: top ? "top" : "bottom", offset: 7 + (useRow ? top ? box.top - row.top : row.bottom - box.bottom : 0) };
}

export type MessageActions = {
  room: TeamRoom;
  onQuote: (message: TeamMessage, file?: TeamFile) => void;
  onPreview: (file: TeamFile) => void;
  onLocate: (file: TeamFile) => void;
  onInsert: (file: TeamFile) => void;
};

export function MessagePart({ room, message, file, children, longText, onQuote, onPreview, onInsert, onLocate }: MessageActions & {
  message: TeamMessage;
  file?: TeamFile;
  children: ReactNode;
  longText?: { open: boolean; toggle: (value: boolean) => void };
}) {
  const content = useRef<HTMLDivElement>(null);
  const [overflow, setOverflow] = useState(false);
  const fold = Boolean(longText && !longText.open);
  useLayoutEffect(() => {
    const node = content.current;
    if (!fold || !node) return;
    const measure = () => setOverflow(node.scrollHeight > node.clientHeight);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, [fold, message.body]);
  const [menu, show] = useState<{ target: HTMLElement; restore: HTMLElement; bounds: HTMLElement; placement: Placement; scroll: number }>();
  const open = (event: MouseEvent<HTMLElement> | KeyboardEvent<HTMLElement>) => {
    event.preventDefault();
    event.stopPropagation();
    const target = event.currentTarget;
    const bounds = target.closest<HTMLElement>("[data-team-history]");
    if (!bounds) return;
    const box = target.getBoundingClientRect();
    const row = target.closest("[data-team-message]")?.getBoundingClientRect() ?? box;
    const restore = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>("button,[tabindex]") : null;
    show({ target, restore: restore && target.contains(restore) ? restore : target, bounds, placement: menuPlacement(box, row, bounds.getBoundingClientRect(), !!file), scroll: bounds.scrollTop });
  };
  useEffect(() => {
    if (!menu) return;
    const { target, bounds, scroll } = menu;
    const close = () => show(undefined);
    const onScroll = () => { if (Math.abs(bounds.scrollTop - scroll) > .5) close(); };
    const rect = bounds.getBoundingClientRect();
    const resize = new ResizeObserver(() => {
      const next = bounds.getBoundingClientRect();
      if (Math.abs(next.width - rect.width) > .5 || Math.abs(next.height - rect.height) > .5 || !target.isConnected) close();
    });
    resize.observe(bounds);
    bounds.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", close);
    return () => {
      resize.disconnect();
      bounds.removeEventListener("scroll", onScroll);
      window.removeEventListener("resize", close);
    };
  }, [menu]);
  const copy = async () => {
    try {
      if (file) await copyTeamFile(room, file);
      else await navigator.clipboard.writeText(message.body);
      toast.success("已复制");
    } catch (error) {
      toast.warning("复制失败", { description: errorMessage(error) });
    }
  };
  return <div className={file ? "team-file-part" : "team-bubble"} tabIndex={file ? -1 : 0}
    aria-haspopup="menu" onContextMenu={open}
    onKeyDown={e => { if (e.key === "ContextMenu" || e.shiftKey && e.key === "F10") open(e); }}>
    {longText ? <Collapsible.Root open={longText.open} onOpenChange={longText.toggle}>
      <Collapsible.Content ref={content} forceMount className="team-bubble-body">{children}</Collapsible.Content>
      {(overflow || longText.open) && <Collapsible.Trigger className="team-row team-bubble-more">
        {longText.open ? "收起全文" : "展开全文"}{longText.open ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
      </Collapsible.Trigger>}
    </Collapsible.Root> : children}
    {menu && <DropdownMenu modal={false} open onOpenChange={value => { if (!value) show(undefined); }}>
      <DropdownMenuTrigger asChild><span tabIndex={-1} aria-hidden="true" className="team-message-anchor"
        style={menu.placement.inset === undefined ? undefined : { top: menu.placement.inset, bottom: "auto", height: 1 }} /></DropdownMenuTrigger>
      <DropdownMenuContent aria-label={file ? "附件操作" : "消息操作"} className="team-message-menu"
        side={menu.placement.side} align="end" sideOffset={menu.placement.offset} collisionBoundary={menu.bounds}
        collisionPadding={8 + 0.5 / (window.devicePixelRatio || 1)} sticky="always" hideWhenDetached
        onCloseAutoFocus={e => e.preventDefault()}
        onEscapeKeyDown={() => menu.restore.focus({ preventScroll: true })}>
        <DropdownMenuItem onSelect={() => onQuote(message, file)}><Quote />引用</DropdownMenuItem>
        <DropdownMenuItem onSelect={() => void copy()}><Copy />复制</DropdownMenuItem>
        {file && <>
          <DropdownMenuItem onSelect={() => void downloadTeamFile(room, file).catch(e => toast.error(errorMessage(e)))}><Download />下载</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => onPreview(file)}><ScanEye />预览</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => onLocate(file)}><LocateFixed />定位来源</DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem onSelect={() => onInsert(file)}><CornerDownLeft />放入对话框</DropdownMenuItem>
        </>}
      </DropdownMenuContent>
    </DropdownMenu>}
  </div>;
}
